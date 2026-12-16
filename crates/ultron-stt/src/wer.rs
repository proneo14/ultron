//! Word error rate (WER), used to score transcripts against references.

/// Lowercase, turn punctuation into spaces (apostrophes are kept inside words),
/// and split into words.
pub fn normalize_words(text: &str) -> Vec<String> {
    let cleaned: String = text
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '\'' {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect();
    cleaned
        .split_whitespace()
        .map(|w| w.trim_matches('\'').to_string())
        .filter(|w| !w.is_empty())
        .collect()
}

/// Minimum number of word substitutions, insertions and deletions needed to
/// turn `reference` into `hypothesis` (Levenshtein distance over words).
pub fn word_edit_distance<S: AsRef<str>>(reference: &[S], hypothesis: &[S]) -> usize {
    let n = hypothesis.len();
    let mut prev: Vec<usize> = (0..=n).collect();
    let mut cur = vec![0usize; n + 1];
    for (i, r) in reference.iter().enumerate() {
        cur[0] = i + 1;
        for (j, h) in hypothesis.iter().enumerate() {
            let sub = prev[j] + usize::from(r.as_ref() != h.as_ref());
            let del = prev[j + 1] + 1;
            let ins = cur[j] + 1;
            cur[j + 1] = sub.min(del).min(ins);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[n]
}

/// Accumulates edits and reference words over many utterances, so the total
/// WER weights each utterance by its length.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WerStats {
    /// Total word edits.
    pub edits: usize,
    /// Total reference words.
    pub reference_words: usize,
}

impl WerStats {
    /// Add one (reference, hypothesis) pair. Returns that pair's own WER.
    pub fn add(&mut self, reference: &str, hypothesis: &str) -> f64 {
        let r = normalize_words(reference);
        let h = normalize_words(hypothesis);
        let edits = word_edit_distance(&r, &h);
        self.edits += edits;
        self.reference_words += r.len();
        ratio(edits, r.len(), h.len())
    }

    /// Total WER so far.
    pub fn wer(&self) -> f64 {
        ratio(self.edits, self.reference_words, self.edits)
    }
}

fn ratio(edits: usize, ref_len: usize, hyp_len: usize) -> f64 {
    if ref_len == 0 {
        // Empty reference: perfect if the hypothesis is empty too, else 100 %.
        return if hyp_len == 0 { 0.0 } else { 1.0 };
    }
    edits as f64 / ref_len as f64
}

/// Word error rate of `hypothesis` against `reference`, after normalisation
/// (case and punctuation are ignored). Can exceed 1.0 with many insertions.
pub fn word_error_rate(reference: &str, hypothesis: &str) -> f64 {
    WerStats::default().add(reference, hypothesis)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_case_and_punctuation() {
        assert_eq!(normalize_words("Open Notepad."), vec!["open", "notepad"]);
        assert_eq!(normalize_words("  Don't-stop, now! "), vec!["don't", "stop", "now"]);
        assert_eq!(normalize_words("'quoted'"), vec!["quoted"]);
        assert!(normalize_words(" ... ").is_empty());
    }

    #[test]
    fn identical_is_zero() {
        assert_eq!(word_error_rate("volume up", "Volume up."), 0.0);
    }

    #[test]
    fn substitution() {
        assert!((word_error_rate("switch to chrome", "switch to rome") - 1.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn deletion_and_insertion() {
        assert_eq!(word_error_rate("open notepad", "open"), 0.5);
        assert_eq!(word_error_rate("open notepad", "please open notepad now"), 1.0);
    }

    #[test]
    fn edit_distance_classic() {
        let r = ["a", "b", "c", "d"];
        let h = ["a", "x", "c"];
        assert_eq!(word_edit_distance(&r, &h), 2);
        let empty: [&str; 0] = [];
        assert_eq!(word_edit_distance(&r, &empty), 4);
        assert_eq!(word_edit_distance(&empty, &h), 3);
    }

    #[test]
    fn empty_reference() {
        assert_eq!(word_error_rate("", ""), 0.0);
        assert_eq!(word_error_rate("", "noise"), 1.0);
    }

    #[test]
    fn stats_weight_by_length() {
        let mut s = WerStats::default();
        s.add("one two three four", "one two three four");
        s.add("stop", "top");
        assert_eq!(s, WerStats { edits: 1, reference_words: 5 });
        assert!((s.wer() - 0.2).abs() < 1e-9);
    }
}
