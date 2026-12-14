/// Reject Han and kana anywhere in a Korean or English caption.
pub(super) fn has_unexpected_script(text: &str, korean: bool) -> bool {
    let mut expected_letters = 0;
    let mut unexpected_letters = 0;
    for ch in text.chars() {
        // Han, hiragana, katakana, and bopomofo (Unicode 17).
        if matches!(
            ch,
            '\u{2e80}'..='\u{2fd5}'
                | '\u{3005}'
                | '\u{3007}'
                | '\u{3021}'..='\u{3029}'
                | '\u{3038}'..='\u{303b}'
                | '\u{3041}'..='\u{3096}'
                | '\u{3099}'..='\u{309f}'
                | '\u{30a1}'..='\u{30fa}'
                | '\u{30fc}'..='\u{30ff}'
                | '\u{3105}'..='\u{312f}'
                | '\u{31a0}'..='\u{31bf}'
                | '\u{31f0}'..='\u{31ff}'
                | '\u{3400}'..='\u{9fff}'
                | '\u{f900}'..='\u{faff}'
                | '\u{ff66}'..='\u{ff9f}'
                | '\u{16fe2}'..='\u{16fe3}'
                | '\u{16ff0}'..='\u{16ff6}'
                | '\u{1aff0}'..='\u{1b16f}'
                | '\u{20000}'..='\u{33479}'
        ) {
            return true;
        }
        let hangul = matches!(
            ch,
            '\u{1100}'..='\u{11ff}'
                | '\u{3130}'..='\u{318f}'
                | '\u{a960}'..='\u{a97f}'
                | '\u{ac00}'..='\u{d7ff}'
        );
        if !korean && hangul {
            unexpected_letters += 1;
        } else if ch.is_alphabetic() {
            expected_letters += 1;
        }
    }
    unexpected_letters > expected_letters
}

#[cfg(test)]
mod tests {
    use super::has_unexpected_script;

    #[test]
    fn rejects_caption_in_an_unexpected_east_asian_script() {
        for korean in [false, true] {
            assert!(has_unexpected_script("今日はいい天気です。", korean));
            assert!(has_unexpected_script("请检查网络连接。", korean));
        }
        assert!(has_unexpected_script("잠깐만 기다려 주세요.", false));
    }

    #[test]
    fn rejects_a_single_han_or_kana_in_a_korean_or_english_caption() {
        for text in [
            "Click the 設 button to continue.",
            "Click the カ button to continue.",
            "Click the ｶ button to continue.",
            "화면에서 設 버튼을 누르세요.",
            "화면에서 あ 버튼을 누르세요.",
            "화면에서 𠀀 버튼을 누르세요.",
        ] {
            assert!(has_unexpected_script(text, true), "{text}");
            assert!(has_unexpected_script(text, false), "{text}");
        }
    }

    #[test]
    fn keeps_short_answers_numbers_and_names_in_korean_or_english() {
        assert!(!has_unexpected_script("Yes.", false));
        assert!(!has_unexpected_script("네.", true));
        assert!(!has_unexpected_script("42", true));
        assert!(!has_unexpected_script("npm run build", true));
        assert!(!has_unexpected_script("Read the notes about Tokyo.", false));
        assert!(!has_unexpected_script(
            "도쿄 지사의 새 문서를 읽어 주세요.",
            true
        ));
    }
}
