use std::collections::{HashMap, HashSet};

use crate::core::scoring::{bm25_term_score, lucene_idf, Bm25Params};
use crate::core::tokenizer::tokenize;
use crate::models::{Chunk, SearchHit};

/// Pure in-memory inverted index over persisted `Chunk`s, ranked with Okapi BM25.
///
/// Responsibilities:
/// - `index.rs` owns the inverted index (`postings`, `chunk_lengths`, `total_tokens`) and retrieval.
/// - `scoring.rs` owns the pure Okapi BM25 math (`lucene_idf`, `bm25_term_score`).
#[derive(Debug, Clone)]
pub struct Bm25Index {
    params: Bm25Params,
    chunks: Vec<Chunk>,
    /// Token count (`|d|`) for each chunk, aligned by slot index with `chunks`.
    chunk_lengths: Vec<usize>,
    /// Inverted index: normalized term -> Vec<(chunk_slot, term_frequency_in_chunk)>.
    postings: HashMap<String, Vec<(usize, u32)>>,
    /// Running sum of token counts across all indexed chunks for O(1) `avgdl`.
    total_tokens: usize,
}

impl Default for Bm25Index {
    fn default() -> Self {
        Self::new()
    }
}

impl Bm25Index {
    pub fn new() -> Self {
        Self::with_params(Bm25Params::default())
    }

    pub fn with_params(params: Bm25Params) -> Self {
        Self {
            params,
            chunks: Vec::new(),
            chunk_lengths: Vec::new(),
            postings: HashMap::new(),
            total_tokens: 0,
        }
    }

    /// Number of chunks currently indexed.
    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    /// Remove all indexed chunks and postings.
    pub fn clear(&mut self) {
        self.chunks.clear();
        self.chunk_lengths.clear();
        self.postings.clear();
        self.total_tokens = 0;
    }

    /// Add a single chunk into the inverted index.
    ///
    /// Example trace for chunk slot 0 with text = "Cuti tahunan dan cuti sakit":
    ///   1. tokenize()      -> ["cuti", "tahunan", "dan", "cuti", "sakit"] (len = 5)
    ///   2. term_freqs      -> {"cuti": 2, "tahunan": 1, "dan": 1, "sakit": 1}
    ///   3. chunk_lengths   -> [5], total_tokens += 5
    ///   4. postings["cuti"] pushes (0, 2); postings["tahunan"] pushes (0, 1); ...
    pub fn add_chunk(&mut self, chunk: Chunk) {
        let tokens = tokenize(&chunk.text);
        let doc_len = tokens.len();
        let slot = self.chunks.len();

        let mut term_freqs: HashMap<String, u32> = HashMap::new();
        for token in tokens {
            *term_freqs.entry(token).or_insert(0) += 1;
        }

        for (term, tf) in term_freqs {
            self.postings.entry(term).or_default().push((slot, tf));
        }

        self.chunks.push(chunk);
        self.chunk_lengths.push(doc_len);
        self.total_tokens += doc_len;
    }

    /// Bulk-load chunks into the index (used when rebuilding from SQLite on startup).
    pub fn add_chunks<I>(&mut self, chunks: I)
    where
        I: IntoIterator<Item = Chunk>,
    {
        for chunk in chunks {
            self.add_chunk(chunk);
        }
    }

    /// Search for the top-`k` most relevant chunks using Okapi BM25 (`core::scoring`).
    ///
    /// Example trace (N = 2 chunks, avgdl = 4.0, query = "cuti tahunan"):
    ///   - query_terms -> {"cuti", "tahunan"} (deduplicated so repeating a word doesn't double score)
    ///   - Look up each term's posting list and accumulate `bm25_term_score(...)` per matching slot.
    ///   - Sort hits by score descending, breaking exact ties deterministically by `chunk.id` ascending.
    pub fn search(&self, query: &str, k: usize) -> Vec<SearchHit> {
        if k == 0 || self.chunks.is_empty() || self.total_tokens == 0 {
            return Vec::new();
        }

        // Deduplicate query terms so repeating the same word ("cuti cuti") does not linearly inflate scores.
        let query_terms: HashSet<String> = tokenize(query).into_iter().collect();
        if query_terms.is_empty() {
            return Vec::new();
        }

        let total_docs = self.chunks.len();
        let avg_doc_len = self.total_tokens as f64 / total_docs as f64;
        let mut scores: HashMap<usize, f64> = HashMap::new();

        for term in &query_terms {
            let Some(posting_list) = self.postings.get(term) else {
                continue;
            };

            let idf = lucene_idf(total_docs, posting_list.len());

            for &(slot, tf) in posting_list {
                let term_score = bm25_term_score(
                    tf,
                    self.chunk_lengths[slot],
                    avg_doc_len,
                    idf,
                    self.params,
                );
                *scores.entry(slot).or_insert(0.0) += term_score;
            }
        }

        let mut hits: Vec<SearchHit> = scores
            .into_iter()
            .filter(|&(_, score)| score > 0.0)
            .map(|(slot, score)| {
                let chunk = &self.chunks[slot];
                SearchHit {
                    chunk_id: chunk.id,
                    document_id: chunk.document_id,
                    file_name: chunk.file_name.clone(),
                    snippet: chunk.text.clone(),
                    score,
                    start_offset: chunk.start_offset,
                    end_offset: chunk.end_offset,
                }
            })
            .collect();

        // Deterministic ordering: highest score first, then lowest chunk_id on exact ties.
        hits.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| a.chunk_id.cmp(&b.chunk_id))
        });

        hits.truncate(k);
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_chunk(id: i64, doc_id: i64, file_name: &str, text: &str) -> Chunk {
        Chunk {
            id,
            document_id: doc_id,
            file_name: file_name.to_string(),
            chunk_index: 0,
            text: text.to_string(),
            start_offset: 0,
            end_offset: text.chars().count(),
        }
    }

    fn print_hits(label: &str, query: &str, hits: &[SearchHit]) {
        println!("\n=== {} | query: {:?} ({} hits) ===", label, query, hits.len());
        for (rank, h) in hits.iter().enumerate() {
            println!(
                "  #{} [chunk {} | doc {} ({}) | score {:.4}] {:?}",
                rank + 1,
                h.chunk_id,
                h.document_id,
                h.file_name,
                h.score,
                h.snippet
            );
        }
    }

    #[test]
    fn ranks_bilingual_english_and_indonesian_chunks_by_relevance() {
        let mut index = Bm25Index::new();
        index.add_chunks([
            make_chunk(
                1,
                1,
                "kebijakan_cuti.txt",
                "Kebijakan cuti tahunan karyawan tetap mencakup 12 hari kerja per tahun.",
            ),
            make_chunk(
                2,
                2,
                "security_policy.txt",
                "All on-premise deployments must run offline with local encryption keys.",
            ),
            make_chunk(
                3,
                3,
                "panduan_perjalanan.txt",
                "Karyawan dapat mengajukan penggantian biaya transportasi dan penginapan.",
            ),
        ]);

        let id_hits = index.search("cuti tahunan karyawan", 5);
        print_hits("bilingual_id", "cuti tahunan karyawan", &id_hits);
        assert_eq!(id_hits.len(), 2);
        assert_eq!(id_hits[0].chunk_id, 1);
        assert!(id_hits[0].score > id_hits[1].score);

        let en_hits = index.search("offline encryption", 5);
        print_hits("bilingual_en", "offline encryption", &en_hits);
        assert_eq!(en_hits.len(), 1);
        assert_eq!(en_hits[0].chunk_id, 2);
    }

    #[test]
    fn tf_saturation_prevents_keyword_stuffing_from_beating_multi_term_match() {
        let mut index = Bm25Index::new();
        index.add_chunks([
            make_chunk(
                1,
                1,
                "stuffed.txt",
                "refund refund refund refund refund refund refund refund refund refund",
            ),
            make_chunk(
                2,
                2,
                "policy.txt",
                "Our customer refund policy allows returns within thirty calendar days.",
            ),
            make_chunk(3, 3, "other1.txt", "Annual hardware maintenance schedule for servers."),
            make_chunk(4, 4, "other2.txt", "Internal office hours and holiday announcements."),
        ]);

        let hits = index.search("refund policy", 5);
        print_hits("tf_saturation", "refund policy", &hits);

        assert_eq!(hits.len(), 2);
        assert_eq!(
            hits[0].chunk_id, 2,
            "natural multi-term match (chunk 2) should outrank keyword-stuffed chunk 1"
        );
        assert!(hits[0].score > hits[1].score);
    }

    #[test]
    fn length_normalization_favors_concise_chunk_over_long_noisy_chunk() {
        let mut index = Bm25Index::new();
        index.add_chunks([
            make_chunk(1, 1, "concise.txt", "Prosedur backup database harian."),
            make_chunk(
                2,
                2,
                "verbose.txt",
                "Dokumen ini membahas sejarah panjang kantor cabang, daftar ruang rapat, \
                 aturan parkir kendaraan, jadwal kebersihan gedung, panduan tamu eksternal, \
                 serta satu catatan singkat mengenai backup di akhir halaman.",
            ),
            make_chunk(3, 3, "unrelated.txt", "Panduan instalasi printer jaringan lokal."),
        ]);

        let hits = index.search("backup", 5);
        print_hits("length_normalization", "backup", &hits);

        assert_eq!(hits.len(), 2);
        assert_eq!(
            hits[0].chunk_id, 1,
            "shorter focused chunk should score higher than long noisy chunk for same single match"
        );
        assert!(hits[0].score > hits[1].score);
    }

    #[test]
    fn lucene_idf_stays_positive_even_when_term_appears_in_most_chunks() {
        let mut index = Bm25Index::new();
        index.add_chunks([
            make_chunk(1, 1, "a.txt", "data keamanan lokal"),
            make_chunk(2, 2, "b.txt", "data jaringan kantor"),
            make_chunk(3, 3, "c.txt", "data laporan bulanan"),
        ]);

        let hits = index.search("data", 5);
        print_hits("small_corpus_positive_idf", "data", &hits);

        assert_eq!(hits.len(), 3);
        assert!(hits.iter().all(|h| h.score > 0.0));
    }

    #[test]
    fn respects_top_k_empty_queries_and_deterministic_tie_breaking() {
        let mut index = Bm25Index::new();
        assert!(index.search("test", 5).is_empty());

        index.add_chunks([
            make_chunk(30, 3, "c.txt", "exact match token"),
            make_chunk(10, 1, "a.txt", "exact match token"),
            make_chunk(20, 2, "b.txt", "exact match token"),
        ]);

        assert!(index.search("   !!! ???   ", 5).is_empty());
        assert!(index.search("exact", 0).is_empty());

        let hits = index.search("exact", 2);
        print_hits("tie_break_and_top_k", "exact", &hits);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].chunk_id, 10);
        assert_eq!(hits[1].chunk_id, 20);
    }
}
