/// Tokenize bilingual (English & Bahasa Indonesia) text into lowercase alphanumeric terms.
///
/// Design choices:
/// - Lowercases with Unicode `.to_lowercase()` so case differences do not hurt recall.
/// - Splits on any non-alphanumeric Unicode character (`!c.is_alphanumeric()`):
///   - Strips punctuation cleanly in both English and Bahasa Indonesia.
///   - Splits hyphenated Indonesian reduplications (e.g. "undang-undang" -> ["undang", "undang"])
///     and English compounds ("on-premise" -> ["on", "premise"]) so partial queries still match.
/// - Deliberately keeps stopwords: Okapi BM25's IDF naturally down-weights high-frequency words
///   ("the", "yang", "dan", "di") while avoiding cross-language false drops or breaking queries
///   such as "tidak ada".
pub fn tokenize(text: &str) -> Vec<String> {
    // Example trace for input: "Undang-Undang No. 27!"
    //   1. split(!alphanumeric) -> ["Undang", "Undang", "No", "", "27", ""]
    //   2. filter(!is_empty)    -> ["Undang", "Undang", "No", "27"]
    //   3. to_lowercase()       -> ["undang", "undang", "no", "27"]
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(|token| token.to_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_english_case_and_punctuation() {
        let input = "DocSearch Lite: 100% Offline, On-Premise Search!";
        let tokens = tokenize(input);
        println!("\n[tokenize EN] {:?} -> {:?}", input, tokens);
        assert_eq!(
            tokens,
            vec!["docsearch", "lite", "100", "offline", "on", "premise", "search"]
        );
    }

    #[test]
    fn handles_bahasa_indonesia_and_reduplication() {
        let input = "Sesuai Undang-Undang No. 27/2022, masing-masing data wajib aman.";
        let tokens = tokenize(input);
        println!("\n[tokenize ID] {:?} -> {:?}", input, tokens);
        assert_eq!(
            tokens,
            vec![
                "sesuai", "undang", "undang", "no", "27", "2022", "masing", "masing", "data",
                "wajib", "aman"
            ]
        );
    }

    #[test]
    fn keeps_stopwords_deliberately_for_bilingual_queries() {
        let input = "Tidak ada biaya tambahan in the contract.";
        let tokens = tokenize(input);
        println!("\n[tokenize stopwords] {:?} -> {:?}", input, tokens);
        assert_eq!(
            tokens,
            vec!["tidak", "ada", "biaya", "tambahan", "in", "the", "contract"]
        );
    }

    #[test]
    fn handles_unicode_punctuation_and_empty_inputs() {
        let input = "“Kebijakan” — Café & Résumé";
        let tokens = tokenize(input);
        println!("\n[tokenize unicode] {:?} -> {:?}", input, tokens);
        assert!(tokenize("").is_empty());
        assert!(tokenize("   \n\t... — “” !?  ").is_empty());
        assert_eq!(tokens, vec!["kebijakan", "café", "résumé"]);
    }
}
