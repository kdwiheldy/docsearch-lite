/// Standard Okapi BM25 defaults (same baseline used by Lucene / Elasticsearch).
pub const DEFAULT_K1: f64 = 1.2;
pub const DEFAULT_B: f64 = 0.75;

/// Tunable Okapi BM25 parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bm25Params {
    /// Controls term-frequency saturation (typical range: 1.2–2.0).
    pub k1: f64,
    /// Controls document/chunk length normalization (0.0 = none, 1.0 = full; typical: 0.75).
    pub b: f64,
}

impl Default for Bm25Params {
    fn default() -> Self {
        Self {
            k1: DEFAULT_K1,
            b: DEFAULT_B,
        }
    }
}

/// Lucene-style smoothed Inverse Document Frequency (IDF):
///
/// `idf(N, df) = ln(1 + (N - df + 0.5) / (df + 0.5))`
///
/// Adding `1.0` inside `ln(...)` ensures IDF stays strictly positive even on small corpora
/// where a term appears in more than half of all chunks (unsmoothed BM25 IDF can go negative).
///
/// Example trace (N = 4 chunks):
///   - rare term   (df = 1): ln(1 + 3.5 / 1.5) = ln(3.3333) ≈ 1.2040
///   - common term (df = 4): ln(1 + 0.5 / 4.5) = ln(1.1111) ≈ 0.1054  (> 0.0!)
pub fn lucene_idf(total_docs: usize, doc_freq: usize) -> f64 {
    if total_docs == 0 || doc_freq == 0 {
        return 0.0;
    }
    let n = total_docs as f64;
    let df = doc_freq as f64;
    (1.0 + (n - df + 0.5) / (df + 0.5)).ln()
}

/// Compute the Okapi BM25 contribution of a single query term in a single chunk:
///
/// `score = idf * (tf * (k1 + 1)) / (tf + k1 * (1 - b + b * (doc_len / avg_doc_len)))`
///
/// Example trace (idf = 1.2040, k1 = 1.2, b = 0.75, doc_len = avg_doc_len = 10.0):
///   - tf = 1  -> 1.2040 * (1 * 2.2)  / (1 + 1.2)  = 1.2040
///   - tf = 2  -> 1.2040 * (2 * 2.2)  / (2 + 1.2)  = 1.6555  (+0.45 gain)
///   - tf = 10 -> 1.2040 * (10 * 2.2) / (10 + 1.2) = 2.3650  (diminishing returns!)
pub fn bm25_term_score(
    tf: u32,
    doc_len: usize,
    avg_doc_len: f64,
    idf: f64,
    params: Bm25Params,
) -> f64 {
    if tf == 0 || doc_len == 0 || avg_doc_len <= 0.0 || idf <= 0.0 {
        return 0.0;
    }
    let tf = tf as f64;
    let dl = doc_len as f64;
    let denom = tf + params.k1 * (1.0 - params.b + params.b * (dl / avg_doc_len));
    idf * (tf * (params.k1 + 1.0)) / denom
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rare_terms_get_higher_idf_and_common_terms_stay_positive() {
        let rare = lucene_idf(10, 1);
        let medium = lucene_idf(10, 5);
        let universal = lucene_idf(10, 10);
        println!(
            "\n[scoring idf N=10] df=1 -> {:.4}, df=5 -> {:.4}, df=10 -> {:.4}",
            rare, medium, universal
        );

        assert!(rare > medium);
        assert!(medium > universal);
        assert!(universal > 0.0, "Lucene IDF must stay positive even at df == N");
    }

    #[test]
    fn term_frequency_shows_diminishing_returns() {
        let params = Bm25Params::default();
        let idf = lucene_idf(10, 2);

        let s1 = bm25_term_score(1, 10, 10.0, idf, params);
        let s2 = bm25_term_score(2, 10, 10.0, idf, params);
        let s10 = bm25_term_score(10, 10, 10.0, idf, params);
        let s11 = bm25_term_score(11, 10, 10.0, idf, params);
        println!(
            "\n[scoring tf saturation] tf=1 -> {:.4}, tf=2 -> {:.4} (+{:.4}), tf=10 -> {:.4}, tf=11 -> {:.4} (+{:.4})",
            s1,
            s2,
            s2 - s1,
            s10,
            s11,
            s11 - s10
        );

        assert!(s2 > s1);
        assert!(s11 > s10);
        // Marginal gain from 10->11 must be much smaller than 1->2.
        assert!((s11 - s10) < (s2 - s1) * 0.1);
    }

    #[test]
    fn shorter_chunks_score_higher_than_longer_chunks_for_same_tf() {
        let params = Bm25Params::default();
        let idf = lucene_idf(10, 2);

        let short = bm25_term_score(1, 5, 20.0, idf, params);
        let average = bm25_term_score(1, 20, 20.0, idf, params);
        let long = bm25_term_score(1, 60, 20.0, idf, params);
        println!(
            "\n[scoring length norm avgdl=20] dl=5 -> {:.4}, dl=20 -> {:.4}, dl=60 -> {:.4}",
            short, average, long
        );

        assert!(short > average);
        assert!(average > long);
    }
}
