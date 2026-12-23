use crate::models::ChunkDraft;

/// Split a document into overlapping, boundary-aware chunks while preserving
/// exact 0-based Unicode character offsets (`[start_offset, end_offset)`).
///
/// Strategy:
/// - Targets `chunk_size` Unicode characters with `chunk_overlap` characters of overlap.
/// - Prefers breaking at paragraph/newline or sentence boundaries in the second half of the
///   window, falling back to the last whitespace boundary so words are not split in half.
/// - Only hard-cuts at `chunk_size` when a single unbroken token exceeds the window.
/// - Trims leading/trailing whitespace from each chunk while adjusting offsets so
///   `text.chars().skip(start).take(end - start)` always reproduces `chunk.text` verbatim.
pub fn chunk_text(text: &str, chunk_size: usize, chunk_overlap: usize) -> Vec<ChunkDraft> {
    if chunk_size == 0 || text.trim().is_empty() {
        return Vec::new();
    }

    let overlap = chunk_overlap.min(chunk_size.saturating_sub(1));

    // Precompute char-index -> UTF-8 byte-index table so slicing never panics on multi-byte chars
    // and offsets are true Unicode character positions rather than raw byte positions.
    let mut chars = Vec::new();
    let mut char_bytes = Vec::new();
    for (byte_idx, ch) in text.char_indices() {
        char_bytes.push(byte_idx);
        chars.push(ch);
    }
    char_bytes.push(text.len());
    // Example trace for input: text = "“Hi” ok" (7 Unicode chars, 11 UTF-8 bytes; ‘“’ and ‘”’ are 3 bytes each):
    //   chars      = ['“', 'H', 'i', '”', ' ', 'o', 'k']         (len = 7)
    //   char_bytes = [ 0,   3,   4,   5,   8,   9,  10, 11]      (len = 8; trailing 11 = text.len())
    // Slicing chars [0..4] uses &text[char_bytes[0]..char_bytes[4]] == &text[0..8] == "“Hi”",
    // with start_offset = 0 and end_offset = 4.

    let total_chars = chars.len();
    let mut chunks = Vec::new();
    let mut start = 0usize;
    let mut prev_end = 0usize;

    while start < total_chars {
        // Skip leading whitespace before starting a new chunk.
        while start < total_chars && chars[start].is_whitespace() {
            start += 1;
        }
        if start >= total_chars {
            break;
        }

        let target_end = (start + chunk_size).min(total_chars);
        let end = if target_end == total_chars {
            total_chars
        } else {
            find_best_break(&chars, start, target_end, prev_end)
        };

        // Trim trailing whitespace inside the chosen window so offsets match text verbatim.
        let mut trimmed_end = end;
        while trimmed_end > start && chars[trimmed_end - 1].is_whitespace() {
            trimmed_end -= 1;
        }

        if trimmed_end > start {
            // Example trace for text = "Satu dua tiga. Empat lima" (chunk_size = 16, overlap = 7):
            //   Iter 1: start=0, target_end=16 -> find_best_break snaps to '.' at idx 13 -> end=14
            //           emits ChunkDraft { chunk_index: 0, text: "Satu dua tiga.", start_offset: 0, end_offset: 14 }
            //           compute_next_start(0, 14, 7) -> raw_next=7 ('a' in "dua") -> snaps forward to 9 ('t')
            //   Iter 2: start=9, target_end=25 -> end=25 (end of text)
            //           emits ChunkDraft { chunk_index: 1, text: "tiga. Empat lima", start_offset: 9, end_offset: 25 }
            let snippet = &text[char_bytes[start]..char_bytes[trimmed_end]];
            chunks.push(ChunkDraft {
                chunk_index: chunks.len(),
                text: snippet.to_string(),
                start_offset: start,
                end_offset: trimmed_end,
            });
            prev_end = trimmed_end;
        }

        if end >= total_chars {
            break;
        }

        start = compute_next_start(&chars, start, end, overlap);
    }

    chunks
}

/// Find the cleanest boundary in `(max(start, prev_end), target_end]` without cutting words
/// when avoidable. Enforcing `break > prev_end` guarantees every chunk covers new text and
/// never snaps back onto the previous chunk's sentence boundary (preventing duplicate subsets).
///
/// Example: chars = "Satu dua tiga. Empat...", start = 0, target_end = 16, prev_end = 0
///   -> preferred_floor = 8; finds '.' at index 13 followed by ' ' -> returns 14 ("Satu dua tiga.").
fn find_best_break(chars: &[char], start: usize, target_end: usize, prev_end: usize) -> usize {
    let progress_floor = prev_end.max(start);
    let preferred_floor = (start + (target_end - start) / 2).max(progress_floor);

    // 1. Prefer a newline boundary past `prev_end` in the second half of the window.
    for i in (preferred_floor..target_end).rev() {
        if chars[i] == '\n' && has_non_whitespace(&chars[progress_floor..i]) {
            return i + 1;
        }
    }

    // 2. Next prefer a sentence boundary (`.`, `!`, `?` followed by whitespace) past `prev_end`.
    for i in (preferred_floor..target_end).rev() {
        if matches!(chars[i], '.' | '!' | '?')
            && i + 1 < chars.len()
            && chars[i + 1].is_whitespace()
            && has_non_whitespace(&chars[progress_floor..=i])
        {
            return i + 1;
        }
    }

    // 3. Next prefer a clause boundary (`;`, `:`, `,` followed by whitespace) past `prev_end`.
    // Requiring trailing whitespace avoids breaking inside numbers ("1,420") or times ("5:30").
    for i in (preferred_floor..target_end).rev() {
        if matches!(chars[i], ';' | ':' | ',')
            && i + 1 < chars.len()
            && chars[i + 1].is_whitespace()
            && has_non_whitespace(&chars[progress_floor..=i])
        {
            return i + 1;
        }
    }

    // 4. Otherwise fall back to the latest whitespace strictly past `prev_end`.
    for i in (progress_floor + 1..target_end).rev() {
        if chars[i].is_whitespace() && has_non_whitespace(&chars[progress_floor..i]) {
            return i;
        }
    }

    // 5. Hard break for a single unbroken token longer than chunk_size (or no break past prev_end).
    target_end
}

fn has_non_whitespace(slice: &[char]) -> bool {
    slice.iter().any(|c| !c.is_whitespace())
}

/// Compute the overlapped start of the next chunk, snapping to a word boundary
/// while guaranteeing strict forward progress (`next_start > start`).
///
/// Example: chars = "Satu dua tiga. ...", start = 0, end = 14, overlap = 7
///   -> raw_next = 7 ('a' in "dua", mid-word) -> skips to next word start -> returns 9 ("tiga.").
fn compute_next_start(chars: &[char], start: usize, end: usize, overlap: usize) -> usize {
    if overlap == 0 {
        return end;
    }

    let raw_next = end.saturating_sub(overlap);
    if raw_next <= start {
        return end;
    }

    let mut candidate = raw_next;

    // If the raw overlap lands mid-word, advance forward to the next word boundary.
    if candidate < end && !chars[candidate].is_whitespace() && !chars[candidate - 1].is_whitespace()
    {
        while candidate < end && !chars[candidate].is_whitespace() {
            candidate += 1;
        }
        while candidate < end && chars[candidate].is_whitespace() {
            candidate += 1;
        }
    }

    if candidate <= start || candidate >= end {
        end
    } else {
        candidate
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn print_chunks(label: &str, chunks: &[ChunkDraft]) {
        println!("\n=== {} ({} chunks) ===", label, chunks.len());
        for c in chunks {
            println!(
                "  [chunk {} | chars {}..{}] {:?}",
                c.chunk_index, c.start_offset, c.end_offset, c.text
            );
        }
    }

    fn assert_offsets_match_source(source: &str, chunks: &[ChunkDraft]) {
        for (idx, chunk) in chunks.iter().enumerate() {
            assert_eq!(chunk.chunk_index, idx);
            assert!(chunk.start_offset < chunk.end_offset);
            let extracted: String = source
                .chars()
                .skip(chunk.start_offset)
                .take(chunk.end_offset - chunk.start_offset)
                .collect();
            assert_eq!(
                extracted, chunk.text,
                "chunk {idx} offsets [{}, {}) did not match source text",
                chunk.start_offset, chunk.end_offset
            );
            if idx > 0 {
                assert!(
                    chunk.end_offset > chunks[idx - 1].end_offset,
                    "chunk {idx} (end={}) must strictly advance past chunk {} (end={})",
                    chunk.end_offset,
                    idx - 1,
                    chunks[idx - 1].end_offset
                );
            }
        }
    }

    #[test]
    fn empty_or_whitespace_returns_no_chunks() {
        let empty = chunk_text("", 100, 20);
        let ws = chunk_text("   \n\t  ", 100, 20);
        print_chunks("empty_input", &empty);
        print_chunks("whitespace_only_input", &ws);
        assert!(empty.is_empty());
        assert!(ws.is_empty());
    }

    #[test]
    fn short_document_produces_single_chunk_with_exact_offsets() {
        let doc = "  Kebijakan cuti tahunan berlaku untuk semua karyawan tetap.  ";
        let chunks = chunk_text(doc, 200, 40);
        print_chunks("short_document", &chunks);

        assert_eq!(chunks.len(), 1);
        assert_eq!(
            chunks[0].text,
            "Kebijakan cuti tahunan berlaku untuk semua karyawan tetap."
        );
        assert_eq!(chunks[0].start_offset, 2);
        assert_offsets_match_source(doc, &chunks);
    }

    #[test]
    fn splits_long_document_at_boundaries_with_overlap() {
        let doc = "First sentence explains offline indexing. Second sentence describes Bahasa Indonesia support. Third sentence covers BM25 ranking details. Fourth sentence explains SQLite persistence across restarts.";
        let chunks = chunk_text(doc, 95, 25);
        print_chunks("long_document (size=95, overlap=25)", &chunks);

        assert!(
            chunks.len() >= 2,
            "expected multiple chunks, got {}",
            chunks.len()
        );
        assert_offsets_match_source(doc, &chunks);

        // Verify consecutive chunks overlap and make strict forward progress.
        for pair in chunks.windows(2) {
            assert!(pair[1].start_offset > pair[0].start_offset);
            assert!(
                pair[1].start_offset < pair[0].end_offset,
                "expected overlap between chunk {} and {}",
                pair[0].chunk_index,
                pair[1].chunk_index
            );
        }
    }

    #[test]
    fn tracks_unicode_character_offsets_not_utf8_byte_offsets() {
        // Contains multi-byte UTF-8 characters: curly quotes (“”), em-dash (—), accented letter (é).
        let doc = "“Kebijakan” — Dokumen café ini menjelaskan prosedur keamanan data on-premise secara lengkap dan aman.";
        let chunks = chunk_text(doc, 45, 10);
        print_chunks("unicode_offsets (size=45, overlap=10)", &chunks);

        assert!(chunks.len() >= 2);
        assert_offsets_match_source(doc, &chunks);
    }

    #[test]
    fn handles_single_unbroken_token_longer_than_chunk_size() {
        let doc = "a".repeat(120);
        let chunks = chunk_text(&doc, 50, 10);
        print_chunks("unbroken_120_chars (size=50, overlap=10)", &chunks);

        assert_eq!(chunks.len(), 3);
        assert_offsets_match_source(&doc, &chunks);
    }

    #[test]
    fn zero_overlap_splits_boundary_context_while_overlap_preserves_it() {
        // Two related sentences where "cuti tahunan" sits right before the boundary
        // and "Syarat" sits right after it.
        let doc = "Semua karyawan tetap berhak mendapatkan fasilitas kantor termasuk cuti tahunan. Syarat pengajuan wajib disetujui manajer minimal tujuh hari sebelumnya.";

        let no_overlap = chunk_text(doc, 95, 0);
        print_chunks("boundary_context (overlap=0)", &no_overlap);
        assert_offsets_match_source(doc, &no_overlap);
        let has_both_without_overlap = no_overlap
            .iter()
            .any(|c| c.text.contains("cuti tahunan") && c.text.contains("Syarat"));
        assert!(
            !has_both_without_overlap,
            "with overlap=0, no single chunk should bridge the two boundary terms"
        );

        let with_overlap = chunk_text(doc, 95, 25);
        print_chunks("boundary_context (overlap=25)", &with_overlap);
        assert_offsets_match_source(doc, &with_overlap);
        let has_both_with_overlap = with_overlap
            .iter()
            .any(|c| c.text.contains("cuti tahunan") && c.text.contains("Syarat"));
        assert!(
            has_both_with_overlap,
            "with ~20-25% overlap, at least one chunk should contain both boundary terms"
        );
    }

    #[test]
    fn excessive_overlap_bloats_chunk_count_compared_to_default_twenty_percent() {
        let doc = "On the morning of April 14, 2025, Dr. Helena Ward stood beside Pier 3 at the Port Alder ferry terminal, squinting through salt mist while comparing two conflicting inspection sheets printed earlier that week—one labeled Rev. 2.4 and the other stamped FINAL (v3.1) by the municipal transit office on Harbor Ave. For nearly forty years, the timber pilings supporting the east slip had absorbed the daily thump of commuter vessels crossing the bay, yet the latest acoustic readings showed localized rot dropping load-bearing margins by roughly 12.75% near Bent No. 14; engineers had originally estimated repairs at $1.8 million, whereas the revised bid climbed to $2.45 million once steel bracing, new LED guidance beacons, and corrosion-resistant fasteners were factored in. Down the concourse, Ms. Clara Ortiz—who manages passenger operations between 5:30 a.m. and 2:00 p.m.—was fielding an entirely different set of headaches, because three consecutive delays had pushed queuing commuters past the old turnstiles and out onto St. Jude Plaza. \"Wait—did the 6:15 a.m. boat really unload at Slip 2 instead of Slip 1?\" shouted a tired cyclist clutching a damp paper pass, prompting a hurried rewrite of the overhead board and reminding everyone why the legacy RFID badge readers (installed back when fares hovered around $2.50 vs. today's $4.75 peak rate) still crashed whenever wet gloves brushed the glass. Meanwhile, half a mile south of the concrete seawall, a very different debate was unfolding around the tidal marsh that borders the construction staging yard. Field technicians tracking dissolved oxygen, turbidity, and eelgrass density warned that heavy barge traffic during low tide could stir fine silt up to 3.2 meters deep, smothering juvenile shellfish beds that local anglers depend on throughout late summer; consequently, the draft mitigation plan proposed temporary silt curtains, strict 4.0-knot speed limits, and quiet-hours piling windows running from 10:00 p.m. to 6:00 a.m. local time and logged in UTC—i.e., synced across contractor tablets so crane operators and marine monitors never worked off staggered shift clocks. Inside the cramped maintenance shack behind Warehouse B, night-shift mechanic Tomas Reyes didn't care much about environmental spreadsheets or PR brochures; his focus stayed locked on the stubborn hydraulic ramp pump, a relic whose pressure gauge fluttered erratically between 1,420 and 1,680 psi whenever ambient temperatures dipped below 8.5°C. Logging each anomaly into a plain CSV file rather than waiting for the sluggish HVAC-controlled desktop to export a formatted PDF report saved him twenty minutes per inspection, though it also meant supervisors frequently overlooked his handwritten footnotes—e.g., \"check seal ring #4 before Friday's storm surge...\"—until a minor leak forced an unplanned tow. By the time the council's budget committee convened on Thursday evening, all four threads had collided into one thorny spreadsheet. Supporters argued that delaying the overhaul risked steeper emergency costs, declining ridership, and costly detours for island residents who commute into the mainland hospital district; critics countered that borrowing heavily without locking down contractor penalties, phased accessibility upgrades, and measurable habitat recovery benchmarks would leave taxpayers footing the bill for cost overruns well into 2029. Even the final motion reflected that uneasy compromise: approve $950,000 immediately for structural stabilization and pump replacement, publish monthly water-clarity snapshots online in raw machine-readable format, test contactless fare kiosks on two high-volume lanes before rolling them out fleet-wide, and reconvene in approx. ninety days to review updated acoustic scans—because, as Dr. Ward scribbled inside the margin of her binder before folding the map shut, every system looks neat on paper until tide, weather, aging steel, and impatient human schedules all arrive at the same dock at once.";

        let default_chunks = chunk_text(&doc, 500, 100); // 20% overlap
        print_chunks("20% overlap", &default_chunks);
        let bloated_chunks = chunk_text(&doc, 500, 400); // 80% overlap
        print_chunks("80% overlap", &bloated_chunks);
        println!(
            "\n=== overlap_bloat (doc={} chars) ===\n  20% overlap (500/100) -> {} chunks\n  80% overlap (500/400) -> {} chunks",
            doc.chars().count(),
            default_chunks.len(),
            bloated_chunks.len()
        );

        assert_offsets_match_source(&doc, &default_chunks);
        assert_offsets_match_source(&doc, &bloated_chunks);
        assert!(
            bloated_chunks.len() > default_chunks.len() * 2,
            "expected 80% overlap ({}) to produce >2x as many chunks as 20% overlap ({})",
            bloated_chunks.len(),
            default_chunks.len()
        );
    }

    #[test]
    fn boundary_snapping_never_splits_words_in_half() {
        let doc = "Prosedur keamanan perusahaan mewajibkan autentikasi lokal tanpa layanan cloud eksternal untuk seluruh dokumen internal.";
        let chars: Vec<char> = doc.chars().collect();
        let chunks = chunk_text(doc, 40, 10);
        print_chunks("word_boundary_snapping (size=40, overlap=10)", &chunks);

        assert!(chunks.len() >= 3);
        assert_offsets_match_source(doc, &chunks);

        for chunk in &chunks {
            if chunk.start_offset > 0 {
                assert!(
                    chars[chunk.start_offset - 1].is_whitespace(),
                    "chunk {} started mid-word: {:?}",
                    chunk.chunk_index,
                    chunk.text
                );
            }
            if chunk.end_offset < chars.len() {
                assert!(
                    chars[chunk.end_offset].is_whitespace(),
                    "chunk {} ended mid-word: {:?}",
                    chunk.chunk_index,
                    chunk.text
                );
            }
        }
    }

    #[test]
    fn breaks_on_clause_punctuation_without_splitting_numbers_or_times() {
        // Contains a comma inside a number ("1,420"), a colon inside a time ("5:30"),
        // and a real semicolon clause boundary followed by whitespace.
        let doc = "Jadwal mulai pukul 5:30 dengan kapasitas 1,420 unit; laporan harian wajib dikirim sebelum sore tiba";
        let chunks = chunk_text(doc, 65, 10);
        print_chunks("clause_punctuation (size=65, overlap=10)", &chunks);

        assert_eq!(chunks.len(), 2);
        assert_offsets_match_source(doc, &chunks);
        assert!(
            chunks[0].text.ends_with(';'),
            "expected chunk 0 to snap cleanly at ';', got {:?}",
            chunks[0].text
        );
        assert!(chunks[0].text.contains("5:30") && chunks[0].text.contains("1,420"));
    }
}
