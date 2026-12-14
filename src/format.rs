use crate::config::{CaseOption, FormatOptions, LineOption, SeparatorOption};

/// Formats clipboard text for single-line preview in the list view:
/// blank lines become `  ↩↩  ` and single line breaks become `  ↩  `.
pub fn format_display_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let mut i = 0;

    while i < len {
        if chars[i] == '\r' || chars[i] == '\n' {
            // Check whether this newline sequence spans a blank line (\r?\n\s*\r?\n)
            let mut j = i;
            if chars[j] == '\r' && j + 1 < len && chars[j + 1] == '\n' {
                j += 2;
            } else {
                j += 1;
            }

            let mut k = j;
            let mut saw_second_break = false;
            while k < len && chars[k].is_whitespace() {
                if chars[k] == '\r' || chars[k] == '\n' {
                    saw_second_break = true;
                }
                k += 1;
            }

            if saw_second_break {
                // Consume up to the end of the last newline in the whitespace run
                let mut end = j;
                let mut scan = j;
                while scan < k {
                    if chars[scan] == '\r' || chars[scan] == '\n' {
                        end = scan + 1;
                    }
                    scan += 1;
                }
                out.push_str("  ↩↩  ");
                i = end;
            } else {
                while j < len && (chars[j] == '\r' || chars[j] == '\n') {
                    j += 1;
                }
                out.push_str("  ↩  ");
                i = j;
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }

    out
}

pub fn format_text(text: &str, opts: &FormatOptions) -> String {
    if text.is_empty() {
        return String::new();
    }

    let mut result = text.to_string();

    if opts.remove_accents {
        result = remove_accents(&result);
    }
    if opts.remove_special {
        result = remove_special(&result);
    }

    result = match opts.line_option {
        LineOption::None => result,
        LineOption::RemoveEmptyLines => remove_empty_lines(&result),
        LineOption::RemoveLineBreaks => remove_line_breaks(&result),
    };

    result = match opts.case_option {
        CaseOption::None => result,
        CaseOption::Uppercase => result.to_uppercase(),
        CaseOption::Lowercase => result.to_lowercase(),
        CaseOption::TitleCase => title_case(&result),
        CaseOption::SentenceCase => sentence_case(&result),
    };

    result = match opts.separator_option {
        SeparatorOption::None => result,
        SeparatorOption::Space => normalize_spaces(&result, " "),
        SeparatorOption::Underscore => normalize_spaces(&result, "_"),
        SeparatorOption::Hyphen => normalize_spaces(&result, "-"),
        SeparatorOption::RemoveSpaces => remove_spaces(&result),
    };

    result
}

pub fn remove_accents(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        out.push(strip_vietnamese_accent(c));
    }
    out
}

fn strip_vietnamese_accent(c: char) -> char {
    match c {
        'à' | 'á' | 'ả' | 'ã' | 'ạ' | 'ă' | 'ằ' | 'ắ' | 'ẳ' | 'ẵ' | 'ặ' | 'â' | 'ầ' | 'ấ' | 'ẩ'
        | 'ẫ' | 'ậ' => 'a',
        'è' | 'é' | 'ẻ' | 'ẽ' | 'ẹ' | 'ê' | 'ề' | 'ế' | 'ể' | 'ễ' | 'ệ' => 'e',
        'ì' | 'í' | 'ỉ' | 'ĩ' | 'ị' => 'i',
        'ò' | 'ó' | 'ỏ' | 'õ' | 'ọ' | 'ô' | 'ồ' | 'ố' | 'ổ' | 'ỗ' | 'ộ' | 'ơ' | 'ờ' | 'ớ' | 'ở'
        | 'ỡ' | 'ợ' => 'o',
        'ù' | 'ú' | 'ủ' | 'ũ' | 'ụ' | 'ư' | 'ừ' | 'ứ' | 'ử' | 'ữ' | 'ự' => 'u',
        'ỳ' | 'ý' | 'ỷ' | 'ỹ' | 'ỵ' => 'y',
        'đ' => 'd',
        'À' | 'Á' | 'Ả' | 'Ã' | 'Ạ' | 'Ă' | 'Ằ' | 'Ắ' | 'Ẳ' | 'Ẵ' | 'Ặ' | 'Â' | 'Ầ' | 'Ấ' | 'Ẩ'
        | 'Ẫ' | 'Ậ' => 'A',
        'È' | 'É' | 'Ẻ' | 'Ẽ' | 'Ẹ' | 'Ê' | 'Ề' | 'Ế' | 'Ể' | 'Ễ' | 'Ệ' => 'E',
        'Ì' | 'Í' | 'Ỉ' | 'Ĩ' | 'Ị' => 'I',
        'Ò' | 'Ó' | 'Ỏ' | 'Õ' | 'Ọ' | 'Ô' | 'Ồ' | 'Ố' | 'Ổ' | 'Ỗ' | 'Ộ' | 'Ơ' | 'Ờ' | 'Ớ' | 'Ở'
        | 'Ỡ' | 'Ợ' => 'O',
        'Ù' | 'Ú' | 'Ủ' | 'Ũ' | 'Ụ' | 'Ư' | 'Ừ' | 'Ứ' | 'Ử' | 'Ữ' | 'Ự' => 'U',
        'Ỳ' | 'Ý' | 'Ỷ' | 'Ỹ' | 'Ỵ' => 'Y',
        'Đ' => 'D',
        _ => c,
    }
}

pub fn normalize_spaces(text: &str, separator: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut first_line = true;

    for segment in split_lines_preserving_endings(text) {
        if !first_line {
            out.push_str(segment.leading_break);
        }
        first_line = false;

        let trimmed = segment.content.trim_matches([' ', '\t']);
        let mut in_space = false;
        for c in trimmed.chars() {
            if c == ' ' || c == '\t' {
                if !in_space {
                    out.push_str(separator);
                    in_space = true;
                }
            } else {
                out.push(c);
                in_space = false;
            }
        }
    }

    out
}

pub fn remove_special(text: &str) -> String {
    let replaced: String = text
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c.is_whitespace() {
                c
            } else {
                ' '
            }
        })
        .collect();
    normalize_spaces(&replaced, " ")
}

pub fn remove_empty_lines(text: &str) -> String {
    let mut lines = Vec::new();
    for segment in split_lines_preserving_endings(text) {
        if !segment.content.is_empty() {
            lines.push(segment.content);
        }
    }
    lines.join("\r\n")
}

pub fn remove_line_breaks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push(' ');
        } else if c == '\n' {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out.trim().to_string()
}

pub fn remove_spaces(text: &str) -> String {
    text.chars().filter(|&c| c != ' ' && c != '\t').collect()
}

pub fn title_case(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (line_idx, raw_line) in text.split('\n').enumerate() {
        if line_idx > 0 {
            out.push('\n');
        }
        let line = raw_line.trim_end_matches('\r');
        let mut word_start = true;
        for c in line.chars() {
            if c == ' ' || c == '-' || c == '_' {
                out.push(c);
                word_start = true;
            } else if word_start {
                for up in c.to_uppercase() {
                    out.push(up);
                }
                word_start = false;
            } else {
                for lo in c.to_lowercase() {
                    out.push(lo);
                }
            }
        }
    }
    out
}

/// Unicode-aware sentence case: lowercases text, then capitalizes the first alphabetic character
/// at the start of text, after sentence terminators (`.`, `!`, `?`, newlines), or after quotes.
pub fn sentence_case(text: &str) -> String {
    let lower = text.to_lowercase();
    let mut out = String::with_capacity(lower.len());
    let mut cap_next = true;

    for c in lower.chars() {
        if c.is_alphabetic() {
            if cap_next {
                for up in c.to_uppercase() {
                    out.push(up);
                }
                cap_next = false;
            } else {
                out.push(c);
            }
        } else if matches!(c, '.' | '!' | '?' | '\r' | '\n' | '"' | '\'') {
            out.push(c);
            cap_next = true;
        } else if c.is_whitespace() {
            out.push(c);
        } else {
            out.push(c);
            cap_next = false;
        }
    }

    out
}

struct LineSegment<'a> {
    leading_break: &'a str,
    content: &'a str,
}

fn split_lines_preserving_endings(text: &str) -> Vec<LineSegment<'_>> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut result = Vec::new();
    let mut i = 0;
    let mut pending_break = "";

    loop {
        let start = i;
        while i < len && bytes[i] != b'\r' && bytes[i] != b'\n' {
            i += 1;
        }
        result.push(LineSegment {
            leading_break: pending_break,
            content: &text[start..i],
        });

        if i >= len {
            break;
        }
        let br_start = i;
        if bytes[i] == b'\r' && i + 1 < len && bytes[i + 1] == b'\n' {
            i += 2;
        } else {
            i += 1;
        }
        pending_break = &text[br_start..i];
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_text_replaces_single_and_blank_newlines() {
        assert_eq!(format_display_text("a\nb"), "a  ↩  b");
        assert_eq!(format_display_text("a\r\nb"), "a  ↩  b");
        assert_eq!(format_display_text("a\n\nb"), "a  ↩↩  b");
        assert_eq!(format_display_text("a\r\n   \r\nb"), "a  ↩↩  b");
    }

    #[test]
    fn remove_vietnamese_accents_complete() {
        assert_eq!(
            remove_accents("Tiếng Việt có dấu: Ăn Ở Đẹp Ý Ước ĐẦY ĐỦ"),
            "Tieng Viet co dau: An O Dep Y Uoc DAY DU"
        );
    }

    #[test]
    fn remove_special_keeps_unicode_letters_and_numbers() {
        assert_eq!(
            remove_special("  hello@world! 123 — tiếng-Việt  "),
            "hello world 123 tiếng Việt"
        );
    }

    #[test]
    fn line_options_work_correctly() {
        let input = "\r\nline 1\r\n\r\nline 2\n\nline 3\n";
        assert_eq!(remove_empty_lines(input), "line 1\r\nline 2\r\nline 3");
        assert_eq!(remove_line_breaks("a\r\nb\nc"), "a b c");
    }

    #[test]
    fn case_options_including_unicode_sentence_case() {
        assert_eq!(
            title_case("hello world-foo_bar\nsecond line"),
            "Hello World-Foo_Bar\nSecond Line"
        );
        assert_eq!(
            sentence_case("XIN CHÀO. ĐÂY LÀ CÂU 2! \"THỬ NGAY\"\nĐẦU DÒNG MỚI"),
            "Xin chào. Đây là câu 2! \"Thử ngay\"\nĐầu dòng mới"
        );
    }

    #[test]
    fn full_pipeline_default_and_slug() {
        let default_opts = FormatOptions::default();
        assert_eq!(
            format_text("Xin chào, thế giới 2026!", &default_opts),
            "XinChaoTheGioi2026"
        );

        let slug_opts = FormatOptions {
            remove_accents: true,
            remove_special: true,
            line_option: LineOption::RemoveLineBreaks,
            case_option: CaseOption::Lowercase,
            separator_option: SeparatorOption::Hyphen,
        };
        assert_eq!(
            format_text("Tiêu đề bài viết!\nSố 1", &slug_opts),
            "tieu-de-bai-viet-so-1"
        );
    }
}
