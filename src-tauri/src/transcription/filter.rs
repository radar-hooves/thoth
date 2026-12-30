//! Transcription output filtering
//!
//! Provides text cleaning and normalisation for transcription output.
//! Runs the dictation cleanup grammar ([`super::itn`]), normalises whitespace,
//! cleans up punctuation, and applies dictionary word replacements.

use super::itn;
use crate::dictionary;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

/// Options for filtering transcription output
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct FilterOptions {
    /// Normalise whitespace (collapse multiple spaces, trim)
    pub normalise_whitespace: bool,
    /// Clean up punctuation (remove duplicate punctuation, fix spacing)
    pub cleanup_punctuation: bool,
    /// Convert to sentence case (capitalise first letter of sentences)
    pub sentence_case: bool,
    /// Apply dictionary word replacements
    #[serde(default = "default_apply_dictionary")]
    pub apply_dictionary: bool,
    /// Apply spoken commands: "new paragraph" / "new line" become line breaks
    /// and "scratch that" drops the sentence before it. Defaults on — this is the dictation
    /// convention used by macOS Dictation, Dragon and Talon.
    #[serde(default = "default_voice_formatting_commands")]
    pub voice_formatting_commands: bool,
    /// Whether "scratch that" removes text. Off for audio from a file, where
    /// nobody is dictating to Thoth.
    #[serde(default = "default_voice_formatting_commands")]
    pub scratch_that: bool,
    /// The dictation cleanup stage (numbers, times, money, units, fillers,
    /// Australian spelling). On by default; off skips the stage entirely.
    #[serde(default = "default_dictation_cleanup")]
    pub dictation_cleanup: bool,
}

fn default_dictation_cleanup() -> bool {
    true
}

fn default_apply_dictionary() -> bool {
    true
}

fn default_voice_formatting_commands() -> bool {
    true
}

impl Default for FilterOptions {
    fn default() -> Self {
        Self {
            normalise_whitespace: true,
            cleanup_punctuation: true,
            sentence_case: false,
            apply_dictionary: true,
            voice_formatting_commands: true,
            scratch_that: true,
            dictation_cleanup: true,
        }
    }
}

/// Multiple whitespace pattern
static MULTI_SPACE_PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" {2,}").unwrap());

/// Duplicate period pattern
static DUPLICATE_PERIOD_PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.{2,}").unwrap());

/// Duplicate exclamation pattern
static DUPLICATE_EXCLAIM_PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"!{2,}").unwrap());

/// Duplicate question pattern
static DUPLICATE_QUESTION_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\?{2,}").unwrap());

/// Space before punctuation pattern
static SPACE_BEFORE_PUNCT_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s+([.!?,;:])").unwrap());

/// Missing space after punctuation pattern
static MISSING_SPACE_AFTER_PUNCT_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([.!?,;:])([A-Za-z])").unwrap());

/// Orphaned punctuation left at the very start of the text — e.g. a pause comma
/// stranded after a leading filler was removed ("Ah, 1995" → ", 1995").
static LEADING_ORPHAN_PUNCT_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*[,;:][\s,;:]*").unwrap());

/// Repeated commas (with optional intervening whitespace) collapse to one — the
/// artefact a mid-sentence filler leaves behind ("was, uh, thinking" → "was, ,
/// thinking").
static REPEATED_COMMA_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r",(?:\s*,)+").unwrap());

/// Sentence start pattern (for capitalisation)
static SENTENCE_START_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(^|[.!?]\s+)([a-z])").unwrap());

/// Spoken formatting command pattern. Matches a standalone "new paragraph" or
/// "new line" dictation command: it must begin a clause (string start, or right
/// after a sentence terminator or comma) AND be closed by a trailing terminator,
/// comma, or end-of-text. That double boundary leaves embedded prose like
/// "a new line of code" untouched while catching "...idea. New paragraph. Next...".
/// Group 1 = the preceding boundary char (re-emitted when it ends a sentence);
/// group 2 = "paragraph" | "line".
static VOICE_COMMAND_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(\A|[.!?]|,)[ \t]*\bnew[ \t]+(paragraph|line)\b[ \t]*([.!?,]|\z)[ \t]*")
        .unwrap()
});

/// "scratch that" as its own command. The boundary before it is checked by
/// [`apply_scratch_that`]; "?" does not close it, since that is a question.
static SCRATCH_THAT_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bscratch[ \t]+that\b[ \t]*(?:([.!,])|\n|\z)").unwrap());

/// Interjections directly before "scratch that", which belong to the command.
static SCRATCH_LEAD_IN_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:\b(?:no|wait|actually|sorry|oh)\b[ \t,]*)+\z").unwrap());

/// Where a sentence or line ends, past any closing quote or bracket. "3.5" is
/// not an end: no space follows.
static SENTENCE_END_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[.!?…]["'”’)\]]*[ \t]|\n"#).unwrap());

/// A clause that makes a "scratch that" after its comma ordinary speech: it
/// reports what somebody said, or sets the condition for doing it.
static PROSE_CLAUSE_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*(?:if|when|whenever|once|unless)\b|\b(?:say|says|said|saying|tell|tells|told|telling|ask|asks|asked|wrote|shouted|yelled|replied)\b(?:\W+\w+){0,2}\W*$")
        .unwrap()
});

/// A comma then a conjunction carries the same sentence on.
static PROSE_TAIL_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^[ \t]*(?:and|or|but)\b").unwrap());

/// The token Parakeet emits for a character its `SentencePiece` vocabulary
/// lacks: `&` among them, so it says `<unk>` where an ampersand belongs.
const UNK_TOKEN: &str = "<unk>";

/// Two single capital letters joined by an ampersand, or by the word the model
/// heard in its place: "S & P", "S and P", "S n P", "Pn L". Group 2 is the
/// spoken "and" / "n" (absent for a written `&`), group 3 the glued "n".
static LETTER_PAIR_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b([A-Z])(?:[ \t]*&[ \t]*|[ \t]+(and|n)[ \t]+|(n)[ \t]+)([A-Z])\b").unwrap()
});

/// Output filter for transcription text
#[derive(Debug, Default)]
pub struct OutputFilter {
    options: FilterOptions,
}

impl OutputFilter {
    /// Create a new output filter with the given options
    pub fn new(options: FilterOptions) -> Self {
        Self { options }
    }

    /// Filter the given text according to the configured options
    pub fn filter(&self, text: &str) -> String {
        let mut result = text.to_string();

        // Apply dictionary replacements first (before other processing)
        if self.options.apply_dictionary {
            result = dictionary::apply_dictionary(&result);
        }

        // The one cleanup stage: numbers, times, money, units, fillers and
        // Australian spelling. It runs before the punctuation and whitespace
        // passes, which tidy whatever it leaves.
        if self.options.dictation_cleanup {
            result = itn::clean(&result);
        }

        if self.options.cleanup_punctuation {
            result = cleanup_punctuation(&result);
        }

        if self.options.normalise_whitespace {
            result = normalise_whitespace(&result);
        }

        if self.options.sentence_case {
            result = apply_sentence_case(&result);
        }

        // Voice formatting commands run last so they own the final line breaks:
        // the earlier whitespace pass is spaces-only and cannot collapse them.
        if self.options.voice_formatting_commands {
            result = apply_voice_commands(&result);
            if self.options.scratch_that {
                result = apply_scratch_that(&result).trim().to_string();
            }
        }

        result
    }
}

/// Normalise whitespace by collapsing multiple spaces and trimming
pub fn normalise_whitespace(text: &str) -> String {
    let result = MULTI_SPACE_PATTERN.replace_all(text, " ");
    result.trim().to_string()
}

/// Clean up punctuation issues
pub fn cleanup_punctuation(text: &str) -> String {
    // Strip punctuation orphaned at the start of the text (e.g. a pause comma
    // stranded after a leading filler was removed) and collapse the doubled
    // commas a mid-sentence filler leaves behind.
    let result = LEADING_ORPHAN_PUNCT_PATTERN.replace_all(text, "");
    let result = REPEATED_COMMA_PATTERN.replace_all(&result, ",");

    // Remove duplicate punctuation (... -> ., !!! -> !, ??? -> ?)
    let result = DUPLICATE_PERIOD_PATTERN.replace_all(&result, ".");
    let result = DUPLICATE_EXCLAIM_PATTERN.replace_all(&result, "!");
    let result = DUPLICATE_QUESTION_PATTERN.replace_all(&result, "?");

    // Remove spaces before punctuation
    let result = SPACE_BEFORE_PUNCT_PATTERN.replace_all(&result, "$1");

    // Add space after punctuation if missing (before a letter)
    MISSING_SPACE_AFTER_PUNCT_PATTERN
        .replace_all(&result, "$1 $2")
        .to_string()
}

/// Write every letter-and-letter term one way, and never leave `<unk>` behind.
///
/// A `<unk>` between two letters becomes `&`, keeping its spacing ("S<unk>P" ->
/// "S&P"); any other `<unk>` is dropped, since what it stood for is unknowable.
/// Then two single capitals joined by `&`, "and" or "n" become one term: "S & P",
/// "S and P" and "Pn L" read "S&P" and "P&L".
///
/// A spoken "and" stays prose where the operator's own dictations show it is
/// not a term: beside the pronoun ("D and I know"), between neighbouring
/// letters, which enumerate ("both A and B", "X and Y"), and in "An", "In",
/// "On" and "Un", which are words. A bare "S P" keeps no trace of the ampersand
/// and reads exactly like spelling ("C I C D"), so it is a dictionary entry's job.
pub fn repair_ampersands(text: &str) -> String {
    let mut unk_free = String::with_capacity(text.len());
    let mut last = 0;
    for (start, _) in text.match_indices(UNK_TOKEN) {
        let end = start + UNK_TOKEN.len();
        let before = &text[last..start];
        let joins_words = text[..start]
            .trim_end_matches([' ', '\t'])
            .ends_with(char::is_alphabetic)
            && text[end..]
                .trim_start_matches([' ', '\t'])
                .starts_with(char::is_alphabetic);
        if joins_words {
            unk_free.push_str(before);
            unk_free.push('&');
        } else {
            unk_free.push_str(before.trim_end_matches([' ', '\t']));
            // Dropping a glued `<unk>` must not fuse its neighbours into one word.
            if unk_free.ends_with(char::is_alphanumeric)
                && text[end..].starts_with(char::is_alphanumeric)
            {
                unk_free.push(' ');
            }
        }
        last = end;
    }
    unk_free.push_str(&text[last..]);

    LETTER_PAIR_PATTERN
        .replace_all(&unk_free, |caps: &regex::Captures| {
            let (left, right) = (caps[1].as_bytes()[0], caps[4].as_bytes()[0]);
            let spoken = caps.get(2).is_some() || caps.get(3).is_some();
            let is_word = caps.get(3).is_some() && matches!(left, b'A' | b'I' | b'O' | b'U');
            if spoken && (left == b'I' || right == b'I' || left.abs_diff(right) == 1 || is_word) {
                caps[0].to_string()
            } else {
                format!("{}&{}", &caps[1], &caps[4])
            }
        })
        .into_owned()
}

/// Convert standalone spoken formatting commands into line breaks.
///
/// "new paragraph" becomes a blank line, "new line" a single break. Only
/// phrases that stand alone as their own clause are converted (see
/// [`VOICE_COMMAND_PATTERN`]), so dictated prose such as "a new line of code" is
/// left untouched. Any break that lands at the very start or end of the text is
/// trimmed away.
pub fn apply_voice_commands(text: &str) -> String {
    let replaced = VOICE_COMMAND_PATTERN.replace_all(text, |caps: &regex::Captures| {
        let lead = caps.get(1).map_or("", |m| m.as_str());
        let kind = caps.get(2).map_or("", |m| m.as_str());
        // Re-emit the preceding char only when it ends the previous sentence; a
        // comma before the command was just the spoken pause, so it is dropped.
        let keep = if matches!(lead, "." | "!" | "?") {
            lead
        } else {
            ""
        };
        let break_str = if kind.eq_ignore_ascii_case("paragraph") {
            "\n\n"
        } else {
            "\n"
        };
        format!("{keep}{break_str}")
    });

    replaced.trim().to_string()
}

/// Drop the text before each "scratch that", back to the previous sentence end
/// or line break. Directly after a line break, only the break goes. At the very
/// start of a dictation there is nothing to remove, so it is ordinary text.
///
/// shortcut: an abbreviation reads as a sentence end ("Dr. Smith is late.
/// Scratch that." leaves "Dr."), which removes too little, never too much.
fn apply_scratch_that(text: &str) -> String {
    const BLANK: [char; 2] = [' ', '\t'];
    let bounded = |s: &str| {
        let s = s.trim_end_matches(BLANK);
        s.is_empty() || s.ends_with(['.', '!', '?', ',', '\n'])
    };

    let mut out = String::new();
    let mut last = 0;
    let mut capitalise = false;
    for caps in SCRATCH_THAT_PATTERN.captures_iter(text) {
        let command = caps.get(0).map_or(0..0, |m| m.range());
        // A closing line break is not part of the command.
        let end = command.end - usize::from(text[command.clone()].ends_with('\n'));
        let before = &text[last..command.start];
        let head = SCRATCH_LEAD_IN_PATTERN.replace(before, "");
        if !bounded(before) && !bounded(&head) {
            continue;
        }
        let head_blank = head.trim_matches(BLANK).is_empty();
        if last == 0 && head_blank {
            continue;
        }
        let comma = caps.get(1).is_some_and(|m| m.as_str() == ",");
        if is_prose(&head, comma.then(|| &text[end..])) {
            continue;
        }

        push_after_command(&mut out, &head, capitalise);
        out.truncate(out.trim_end_matches(BLANK).len());
        if !head_blank && out.ends_with('\n') {
            out.truncate(out.trim_end_matches('\n').len());
        } else {
            let sentence = out
                .trim_end_matches(|c: char| c.is_whitespace() || ".!?,".contains(c))
                .len();
            out.truncate(sentence);
            let keep = SENTENCE_END_PATTERN
                .find_iter(&out)
                .last()
                .map_or(0, |m| m.end());
            out.truncate(keep);
        }

        capitalise = comma;
        last = end;
    }

    if last == 0 {
        return text.to_string();
    }
    push_after_command(&mut out, &text[last..], capitalise);
    out
}

/// Whether a command that follows mid-sentence is really part of the sentence.
/// `after` is what follows the command's comma, when one closes it.
fn is_prose(head: &str, after: Option<&str>) -> bool {
    let head = head.trim_end_matches([' ', '\t']);
    if head.is_empty() || head.ends_with(['.', '!', '?', '\n']) {
        return false;
    }
    let clause = head
        .trim_end_matches([' ', ','])
        .rsplit(['.', '!', '?', ',', '\n'])
        .next()
        .unwrap_or_default();
    PROSE_CLAUSE_PATTERN.is_match(clause)
        || (head.ends_with(',') && after.is_some_and(|a| PROSE_TAIL_PATTERN.is_match(a)))
}

/// Join what follows a removal: one space between, none around a line break.
fn push_after_command(out: &mut String, next: &str, capitalise: bool) {
    let next = next.trim_start_matches([' ', '\t']);
    if next.is_empty() {
        return;
    }
    out.truncate(out.trim_end_matches([' ', '\t']).len());
    if !out.is_empty() && !out.ends_with('\n') && !next.starts_with('\n') {
        out.push(' ');
    }
    match next.char_indices().find(|(_, c)| c.is_alphabetic()) {
        Some((i, c)) if capitalise => {
            out.push_str(&next[..i]);
            out.extend(c.to_uppercase());
            out.push_str(&next[i + c.len_utf8()..]);
        }
        _ => out.push_str(next),
    }
}

/// Restore the casing of `original` onto `converted`.
///
/// Handles the three cases dictation produces: all-lower, Capitalised, and
/// ALL-CAPS. Mixed/other casings fall back to matching the leading capital.
pub(crate) fn restore_case(original: &str, converted: &str) -> String {
    let all_upper =
        original.chars().all(|c| !c.is_lowercase()) && original.chars().any(|c| c.is_uppercase());
    if all_upper {
        return converted.to_uppercase();
    }
    if original.chars().next().is_some_and(|c| c.is_uppercase()) {
        let mut chars = converted.chars();
        return match chars.next() {
            Some(first) => first.to_uppercase().chain(chars).collect(),
            None => String::new(),
        };
    }
    converted.to_string()
}

/// Apply sentence case (capitalise first letter of each sentence)
pub fn apply_sentence_case(text: &str) -> String {
    SENTENCE_START_PATTERN
        .replace_all(text, |caps: &regex::Captures| {
            let prefix = caps.get(1).map_or("", |m| m.as_str());
            let letter = caps.get(2).map_or("", |m| m.as_str());
            format!("{}{}", prefix, letter.to_uppercase())
        })
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Whitespace normalisation tests

    #[test]
    fn test_collapse_multiple_spaces() {
        assert_eq!(normalise_whitespace("hello  world"), "hello world");
        assert_eq!(normalise_whitespace("hello    world"), "hello world");
    }

    #[test]
    fn test_trim_whitespace() {
        assert_eq!(normalise_whitespace("  hello  "), "hello");
        assert_eq!(normalise_whitespace("   hello world   "), "hello world");
    }

    #[test]
    fn test_preserve_single_spaces() {
        assert_eq!(normalise_whitespace("hello world"), "hello world");
    }

    #[test]
    fn test_empty_string() {
        assert_eq!(normalise_whitespace(""), "");
        assert_eq!(normalise_whitespace("   "), "");
    }

    // Punctuation cleanup tests

    #[test]
    fn test_remove_duplicate_periods() {
        assert_eq!(cleanup_punctuation("Hello..."), "Hello.");
        assert_eq!(cleanup_punctuation("What.."), "What.");
    }

    #[test]
    fn test_remove_duplicate_exclamations() {
        assert_eq!(cleanup_punctuation("Hello!!!"), "Hello!");
        assert_eq!(cleanup_punctuation("Wow!!"), "Wow!");
    }

    #[test]
    fn test_remove_duplicate_questions() {
        assert_eq!(cleanup_punctuation("What???"), "What?");
        assert_eq!(cleanup_punctuation("Really??"), "Really?");
    }

    #[test]
    fn test_remove_space_before_punctuation() {
        assert_eq!(cleanup_punctuation("Hello ."), "Hello.");
        assert_eq!(cleanup_punctuation("What ?"), "What?");
        assert_eq!(cleanup_punctuation("Wow !"), "Wow!");
    }

    #[test]
    fn test_add_space_after_punctuation() {
        assert_eq!(cleanup_punctuation("Hello.World"), "Hello. World");
        assert_eq!(cleanup_punctuation("What?Really"), "What? Really");
    }

    #[test]
    fn test_punctuation_combined() {
        assert_eq!(cleanup_punctuation("Hello ...World"), "Hello. World");
        assert_eq!(cleanup_punctuation("What ??Really"), "What? Really");
    }

    #[test]
    fn test_strip_leading_orphan_punctuation() {
        // A pause comma stranded at the start (filler removed before a word that
        // was already capitalised, e.g. a name or "I").
        assert_eq!(cleanup_punctuation(", I see"), "I see");
        assert_eq!(cleanup_punctuation("  ; hello"), "hello");
    }

    #[test]
    fn test_collapse_repeated_commas() {
        assert_eq!(cleanup_punctuation("was, , thinking"), "was, thinking");
        assert_eq!(cleanup_punctuation("a,,b"), "a, b");
    }

    // Ampersand repair tests. The inputs are Parakeet's own output, verbatim
    // from the operator's history: his test of 08/10/2026 and every earlier
    // dictation that carried a `<unk>`.

    #[test]
    fn spoken_ampersand_terms_come_out_one_way() {
        for (heard, written) in [
            ("P and L.", "P&L."),
            ("Pn L", "P&L"),
            ("P<unk>L.", "P&L."),
            ("S and P", "S&P"),
            ("S and P futures.", "S&P futures."),
            (
                "it could be S<unk>P futures, it could be",
                "it could be S&P futures, it could be",
            ),
            ("An M<unk>S digital twin?", "An M&S digital twin?"),
            ("a 100% V<unk>V or smoke test", "a 100% V&V or smoke test"),
            ("I'll V and V it.", "I'll V&V it."),
            ("For R and D stuff", "For R&D stuff"),
            ("all the T and E's", "all the T&E's"),
            ("the Q<unk>A session", "the Q&A session"),
            ("an M and A deal", "an M&A deal"),
            ("S & P", "S&P"),
            ("S n P", "S&P"),
        ] {
            assert_eq!(repair_ampersands(heard), written, "from {heard:?}");
        }
    }

    #[test]
    fn a_letter_pair_with_no_trace_of_the_ampersand_is_left_alone() {
        // "S P" is how Parakeet wrote S&P three times in five, and how it writes
        // spelled-out letters every time; only the dictionary can tell them apart.
        for text in [
            "S P 500.",
            "S P.",
            "S P Futures.",
            "C I C D",
            "S U P A T O O L",
        ] {
            assert_eq!(repair_ampersands(text), text);
        }
    }

    #[test]
    fn a_spoken_and_that_is_not_a_term_is_left_alone() {
        for text in [
            "is fact D and I know that",
            "a mix of both A and B.",
            "somewhere between C and D.",
            "through the X and Y coordinates.",
            "both B and A.",
            "I and I went into the settings",
            "On I go.",
            "An L L M can reason",
            "In A minor",
        ] {
            assert_eq!(repair_ampersands(text), text);
        }
    }

    #[test]
    fn unk_never_survives() {
        assert_eq!(repair_ampersands("AT<unk>T"), "AT&T");
        assert_eq!(repair_ampersands("Tom <unk> Jerry"), "Tom & Jerry");
        // C#, most likely, but no symbol can be read back from a lone `<unk>`.
        assert_eq!(
            repair_ampersands("like Swift, or C or C<unk>. And on"),
            "like Swift, or C or C. And on"
        );
        assert_eq!(repair_ampersands("ends here <unk>"), "ends here");
        assert_eq!(repair_ampersands("<unk>"), "");
        // Between digits it is as likely `+` or `=`, so no symbol is guessed,
        // and the two numbers stay two.
        assert_eq!(repair_ampersands("2<unk>2"), "2 2");
        assert_eq!(repair_ampersands("C++ is C<unk><unk>"), "C++ is C");
    }

    #[test]
    fn a_written_ampersand_is_untouched() {
        for text in ["S&P 500", "P&L", "AT&T", "Marks & Spencer"] {
            assert_eq!(repair_ampersands(text), text);
        }
    }

    // Sentence case tests

    #[test]
    fn test_capitalise_first_letter() {
        assert_eq!(apply_sentence_case("hello world"), "Hello world");
    }

    #[test]
    fn test_capitalise_after_period() {
        assert_eq!(apply_sentence_case("hello. world"), "Hello. World");
    }

    #[test]
    fn test_capitalise_after_question() {
        assert_eq!(apply_sentence_case("what? yes"), "What? Yes");
    }

    #[test]
    fn test_capitalise_after_exclamation() {
        assert_eq!(apply_sentence_case("wow! amazing"), "Wow! Amazing");
    }

    #[test]
    fn test_preserve_existing_capitals() {
        assert_eq!(apply_sentence_case("Hello World"), "Hello World");
    }

    #[test]
    fn test_multiple_sentences() {
        assert_eq!(
            apply_sentence_case("hello. how are you? fine! good."),
            "Hello. How are you? Fine! Good."
        );
    }

    // OutputFilter integration tests

    #[test]
    fn test_filter_with_all_options() {
        let filter = OutputFilter::new(FilterOptions {
            normalise_whitespace: true,
            cleanup_punctuation: true,
            sentence_case: true,
            apply_dictionary: false, // Disable for test isolation
            voice_formatting_commands: false,
            scratch_that: true,
            dictation_cleanup: true,
        });

        let input = "um, I was like  thinking...what do you think ??";
        let result = filter.filter(input);

        // "um" and its pause comma removed (no orphaned leading comma); "like"
        // preserved (not a hesitation sound); spaces normalised; punctuation
        // cleaned; sentence case applied
        assert_eq!(result, "I was like thinking. What do you think?");
    }

    #[test]
    fn test_filter_with_no_options() {
        let filter = OutputFilter::new(FilterOptions {
            normalise_whitespace: false,
            cleanup_punctuation: false,
            sentence_case: false,
            apply_dictionary: false,
            voice_formatting_commands: false,
            scratch_that: true,
            dictation_cleanup: true,
        });

        let input = "hello world...";
        let result = filter.filter(input);

        // Should not modify the text
        assert_eq!(result, "hello world...");
    }

    #[test]
    fn test_dictation_cleanup_off_skips_the_stage() {
        let on = FilterOptions {
            apply_dictionary: false,
            ..FilterOptions::default()
        };
        let off = FilterOptions {
            dictation_cleanup: false,
            ..on.clone()
        };
        let input = "um the color is twenty three";

        let cleaned = OutputFilter::new(on).filter(input);
        let untouched = OutputFilter::new(off).filter(input);

        assert_ne!(cleaned, untouched);
        assert_eq!(untouched, input);
    }

    #[test]
    fn test_filter_defaults() {
        let options = FilterOptions::default();

        assert!(options.normalise_whitespace);
        assert!(options.cleanup_punctuation);
        assert!(!options.sentence_case);
        assert!(options.apply_dictionary);
        assert!(options.voice_formatting_commands);
    }

    #[test]
    fn test_filter_runs_the_cleanup_stage() {
        let filter = OutputFilter::new(FilterOptions {
            normalise_whitespace: false,
            cleanup_punctuation: false,
            sentence_case: false,
            apply_dictionary: false,
            voice_formatting_commands: false,
            scratch_that: true,
            dictation_cleanup: true,
        });

        assert_eq!(
            filter.filter("Um the colour costs forty five dollars fifty"),
            "The colour costs $45.50"
        );
    }

    #[test]
    fn test_filter_only_whitespace() {
        let filter = OutputFilter::new(FilterOptions {
            normalise_whitespace: true,
            cleanup_punctuation: false,
            sentence_case: false,
            apply_dictionary: false,
            voice_formatting_commands: false,
            scratch_that: true,
            dictation_cleanup: true,
        });

        let input = "  hello   world  ";
        assert_eq!(filter.filter(input), "hello world");
    }

    #[test]
    fn test_filter_empty_string() {
        let filter = OutputFilter::new(FilterOptions {
            normalise_whitespace: true,
            cleanup_punctuation: true,
            sentence_case: false,
            apply_dictionary: false,
            voice_formatting_commands: false,
            scratch_that: true,
            dictation_cleanup: true,
        });
        assert_eq!(filter.filter(""), "");
    }

    // "scratch that" tests

    fn scratched(heard: &str) -> String {
        OutputFilter::new(FilterOptions {
            apply_dictionary: false,
            dictation_cleanup: false,
            cleanup_punctuation: false,
            normalise_whitespace: false,
            sentence_case: false,
            ..FilterOptions::default()
        })
        .filter(heard)
    }

    #[test]
    fn scratch_that_examples() {
        let cases = [
            ("Meet at five. Scratch that. Meet at six.", "Meet at six."),
            (
                "Book the room. Meet at five. Scratch that. Meet at six.",
                "Book the room. Meet at six.",
            ),
            ("Meet at five, scratch that, meet at six.", "Meet at six."),
            (
                "Meet at five. No, wait, scratch that. Meet at six.",
                "Meet at six.",
            ),
            ("Meet at five. Actually, scratch that. Six.", "Six."),
            (
                "One. Two. Three. Scratch that. Scratch that. Four.",
                "One. Four.",
            ),
            ("One. Scratch that. Scratch that.", ""),
            ("One. Scratch that. Scratch that. Scratch that.", ""),
            (
                "It costs 3.5 million. Scratch that. It is free.",
                "It is free.",
            ),
            (
                "First. New line. Second. Scratch that. Third.",
                "First.\nThird.",
            ),
            (
                "First. New paragraph. Scratch that. Second.",
                "First. Second.",
            ),
            ("First, new line, second, scratch that.", "First"),
            (
                "First. New line. Second. Scratch that. Scratch that. Third.",
                "Third.",
            ),
            ("One. Two. Scratch that, new line, three.", "One.\nthree."),
            // A closing quote or bracket still ends its sentence.
            (
                "He said \"hi.\" Meet at five. Scratch that.",
                "He said \"hi.\"",
            ),
            ("(Draft one.) Meet at five. Scratch that.", "(Draft one.)"),
            ("Wait… Meet at five. Scratch that.", "Wait…"),
            // A correction is still heard after a comma.
            (
                "Call Sam. Meet when you can, at five, scratch that, at six.",
                "Call Sam. At six.",
            ),
            (
                "Meet at five. Scratch that, and meet at six.",
                "And meet at six.",
            ),
        ];
        for (heard, expected) in cases {
            assert_eq!(scratched(heard), expected, "heard: {heard}");
        }
    }

    #[test]
    fn scratch_that_leaves_prose_alone() {
        for heard in [
            "Scratch that.",
            "Scratch that, use Postgres.",
            "Actually, scratch that.",
            "We should scratch that idea.",
            "Done. Scratch that itch.",
            "He said \"scratch that.\" Then he left.",
            "Fine. Scratch that?",
            "He told me, scratch that, and left.",
            "He said, scratch that.",
            "She said no, scratch that.",
            "Go on. Tell him, scratch that.",
            "If it itches, scratch that.",
            "When the dog asks, scratch that.",
            "Take the ticket, scratch that, and hand it back.",
        ] {
            assert_eq!(scratched(heard), heard);
        }
    }

    #[test]
    fn scratch_that_is_ordinary_speech_in_a_file() {
        let filter = OutputFilter::new(FilterOptions {
            apply_dictionary: false,
            dictation_cleanup: false,
            scratch_that: false,
            ..FilterOptions::default()
        });
        let input = "Meet at five. Scratch that. Meet at six.";
        assert_eq!(filter.filter(input), input);
    }

    #[test]
    fn scratch_that_is_off_with_the_voice_commands_toggle() {
        let filter = OutputFilter::new(FilterOptions {
            apply_dictionary: false,
            voice_formatting_commands: false,
            dictation_cleanup: false,
            ..FilterOptions::default()
        });
        let input = "Meet at five. Scratch that. Meet at six.";
        assert_eq!(filter.filter(input), input);
    }

    // Voice formatting command tests

    #[test]
    fn test_voice_new_paragraph_inserts_blank_line() {
        let input = "First idea. New paragraph. Second idea.";
        assert_eq!(apply_voice_commands(input), "First idea.\n\nSecond idea.");
    }

    #[test]
    fn test_voice_new_line_inserts_single_break() {
        let input = "First item. New line. Second item.";
        assert_eq!(apply_voice_commands(input), "First item.\nSecond item.");
    }

    #[test]
    fn test_voice_case_insensitive() {
        let input = "Done. NEW PARAGRAPH. Next.";
        assert_eq!(apply_voice_commands(input), "Done.\n\nNext.");
    }

    #[test]
    fn test_voice_command_at_start_trims_leading_break() {
        let input = "New paragraph. Hello there.";
        assert_eq!(apply_voice_commands(input), "Hello there.");
    }

    #[test]
    fn test_voice_command_at_end_trims_trailing_break() {
        let input = "All done. New paragraph.";
        assert_eq!(apply_voice_commands(input), "All done.");
    }

    #[test]
    fn test_voice_multiple_paragraph_breaks() {
        let input = "One. New paragraph. Two. New paragraph. Three.";
        assert_eq!(apply_voice_commands(input), "One.\n\nTwo.\n\nThree.");
    }

    #[test]
    fn test_voice_comma_boundary_is_dropped() {
        // A comma before the command was just the spoken pause, so it is dropped.
        let input = "First, new line, second";
        assert_eq!(apply_voice_commands(input), "First\nsecond");
    }

    #[test]
    fn test_voice_embedded_phrase_not_converted() {
        // "new line" mid-sentence is prose, not a standalone command.
        let input = "I need to add a new line of code here.";
        assert_eq!(apply_voice_commands(input), input);
    }

    #[test]
    fn test_voice_clause_start_but_no_closing_boundary_not_converted() {
        // Begins a clause but continues as a sentence (no closing terminator), so
        // it is real prose and must be left alone.
        let input = "We are done. New line of poetry follows.";
        assert_eq!(apply_voice_commands(input), input);
    }

    #[test]
    fn test_voice_plural_not_converted() {
        let input = "Start. New paragraphs are nice.";
        assert_eq!(apply_voice_commands(input), input);
    }

    #[test]
    fn test_voice_no_command_passthrough() {
        let input = "Just an ordinary sentence with no commands.";
        assert_eq!(apply_voice_commands(input), input);
    }

    #[test]
    fn test_voice_filter_integration_default_on() {
        let filter = OutputFilter::new(FilterOptions {
            normalise_whitespace: true,
            cleanup_punctuation: true,
            sentence_case: false,
            apply_dictionary: false,
            voice_formatting_commands: true,
            scratch_that: true,
            dictation_cleanup: true,
        });
        assert_eq!(
            filter.filter("First thought. New paragraph. Second thought."),
            "First thought.\n\nSecond thought."
        );
    }

    #[test]
    fn test_voice_disabled_leaves_command_text() {
        let filter = OutputFilter::new(FilterOptions {
            normalise_whitespace: true,
            cleanup_punctuation: true,
            sentence_case: false,
            apply_dictionary: false,
            voice_formatting_commands: false,
            scratch_that: true,
            dictation_cleanup: true,
        });
        assert_eq!(
            filter.filter("First thought. New paragraph. Second thought."),
            "First thought. New paragraph. Second thought."
        );
    }

    #[test]
    fn test_real_world_transcription() {
        let filter = OutputFilter::new(FilterOptions {
            normalise_whitespace: true,
            cleanup_punctuation: true,
            sentence_case: true,
            apply_dictionary: false, // Disable for test isolation
            voice_formatting_commands: false,
            scratch_that: true,
            dictation_cleanup: true,
        });

        let input = "um so like I was thinking you know about the project...and uh I think we should like move forward with it what do you think ??";
        let result = filter.filter(input);

        // "um" and "uh" removed; "like" and "you know" preserved; punctuation cleaned; sentence case applied
        assert_eq!(
            result,
            "So like I was thinking you know about the project. And I think we should like move forward with it what do you think?"
        );
    }

    #[test]
    fn test_leading_filler_repaired_without_sentence_case() {
        // Reproduces the reported bug under the real defaults: the engine emits
        // native casing, so sentence_case stays OFF. A leading "Ah," must still
        // be repaired (comma dropped, "so" capitalised) rather than left as
        // ", so then...".
        let filter = OutputFilter::new(FilterOptions {
            normalise_whitespace: true,
            cleanup_punctuation: true,
            sentence_case: false,
            apply_dictionary: false,
            voice_formatting_commands: true,
            scratch_that: true,
            dictation_cleanup: true,
        });

        assert_eq!(
            filter.filter("Ah, so then, but it comes back to what I was saying."),
            "So then, but it comes back to what I was saying."
        );
        // Mid-sentence filler with its pause commas: all three go together.
        assert_eq!(
            filter.filter("I was, uh, thinking about it."),
            "I was thinking about it."
        );
    }
}
