//! 정규화된 큐 → SRT 텍스트 (플레이어 워커 mpv `sub-add` 임시 파일용). 이 모듈은 파일을 쓰지 않는다.

use super::Cue;
use std::fmt::Write;

/// UTF-8 BOM 으로 시작하는 SRT 문자열
pub fn to_srt(cues: &[Cue]) -> String {
    let mut out = String::from('\u{feff}');
    for (i, c) in cues.iter().enumerate() {
        let _ = write!(
            out,
            "{}\n{} --> {}\n{}\n\n",
            i + 1,
            clock(c.start_ms),
            clock(c.end_ms),
            markup_safe(&c.text)
        );
    }
    out
}

fn clock(ms: i64) -> String {
    let ms = ms.max(0);
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

/// SRT 파서는 `<` 를 마크업(`<b>` 등) 시작으로 읽을 수 있다 - 옛 libVLC subsdec 는 그 뒤 텍스트를 삼키거나 깨뜨렸다(PoC P6 실측, libVLC 한정: "A<B" → "A", "x < y & z > w" → "x <y> w"). libmpv 에서는 재측정하지 않았으므로 보수적으로 유지한다.
/// 엔티티(`&amp;` 등)는 해석하지 않고 글자 그대로 보이므로 `&` 는 건드리지 않는다(P6, libVLC 기준). 그래서 꺾쇠만 모양이 비슷한 낫표 부호로 바꾼다.
fn markup_safe(text: &str) -> String {
    text.replace('<', "\u{2039}").replace('>', "\u{203a}")
}

/// WebVTT 문자열 (BOM 없음). 내보내기용 - 플레이어용 [`to_srt`] 와 달리 `<`·`>`·`&` 를 엔티티로 이스케이프한다
/// (텍스트 안의 `-->` 가 큐 구분으로 읽히지 않는다).
pub fn to_vtt(cues: &[Cue]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for c in cues {
        let _ = write!(
            out,
            "{} --> {}\n{}\n\n",
            vtt_clock(c.start_ms),
            vtt_clock(c.end_ms),
            vtt_escape(&c.text)
        );
    }
    out
}

fn vtt_clock(ms: i64) -> String {
    let ms = ms.max(0);
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

fn vtt_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    // Categories: Happy(형식) / Boundary(100시간 이상·빈 목록) / Validation(이스케이프)
    use super::*;

    fn cue(start_ms: i64, end_ms: i64, text: &str) -> Cue {
        Cue {
            start_ms,
            end_ms,
            text: text.to_string(),
        }
    }

    #[test]
    fn t_subexport_01_vtt_format_header_dot_millis_escape() {
        // Arrange
        let cues = [
            cue(0, 1_500, "안녕하세요"),
            cue(3_723_004, 360_000_000 + 59_999, "a & b <i> --> c"),
        ];

        // Act
        let vtt = to_vtt(&cues);

        // Assert
        assert!(vtt.starts_with("WEBVTT\n\n"), "no BOM, header first");
        assert!(!vtt.starts_with('\u{feff}'));
        assert!(vtt.contains("00:00:00.000 --> 00:00:01.500\n안녕하세요\n\n"));
        // 100시간 이상은 자리수가 늘어난다 (잘리지 않는다)
        assert!(vtt.contains("01:02:03.004 --> 100:00:59.999\n"));
        // `& < >` 이스케이프 - 텍스트 안 `-->` 가 구분자로 읽히지 않는다
        assert!(vtt.contains("a &amp; b &lt;i&gt; --&gt; c\n\n"));
        assert!(vtt.ends_with("\n\n"));
    }

    #[test]
    fn t_subexport_02_empty_cues_give_header_only_and_srt_stays_bom_only() {
        assert_eq!(to_vtt(&[]), "WEBVTT\n\n");
        assert_eq!(to_srt(&[]), "\u{feff}");
    }

    #[test]
    fn t_subexport_01b_srt_behavior_is_unchanged() {
        let srt = to_srt(&[cue(1_000, 2_000, "a<b>")]);
        assert_eq!(
            srt,
            "\u{feff}1\n00:00:01,000 --> 00:00:02,000\na\u{2039}b\u{203a}\n\n"
        );
    }
}
