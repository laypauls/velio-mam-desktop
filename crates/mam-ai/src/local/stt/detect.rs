//! 언어 사전 감지 - whisper-cli 가 stderr 에 찍는 감지 줄 파싱과 표본 투표 (순수 함수).
//!
//! whisper.cpp 는 `-l auto` 일 때 **첫 30초 창 하나**로 언어를 정하고 끝까지 고정한다. 도입부가 음악·무음이면
//! 오판이 그대로 확정되므로, 본 전사 전에 여러 위치의 30초 창을 따로 감지해 투표로 정한다.
//!
//! 감지 줄 형식은 동봉 whisper-cli 빌드에 의존한다(`-dl` 은 `-np` 없이 실행해야 이 줄이 나온다). 사이드카를
//! 갱신하면 이 파일의 시험 픽스처를 다시 확인한다.

use std::collections::BTreeMap;

/// 이 길이(초) 이하이면 사전 감지를 하지 않는다 (첫 30초가 전체의 큰 부분이다).
pub(super) const DETECT_MIN_SECS: u64 = 90;
/// 표본 창 길이 (whisper 의 감지 창과 같다).
pub(super) const WINDOW_MS: u64 = 30_000;
/// 표본 위치 - 전체 길이의 백분율.
const SAMPLE_PERCENTS: [u64; 3] = [10, 30, 50];
/// 이 확신도 미만의 표본은 투표에서 뺀다.
pub(super) const MIN_CONFIDENCE: f64 = 0.5;

const MARKER: &str = "auto-detected language:";

/// 감지 한 번의 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct Detection {
    /// whisper 언어 코드 (`ko`, `ja`, `haw` …) - 소문자 2~3자.
    pub lang: String,
    /// 확신도 0..=1.
    pub prob: f64,
}

/// 길이(초) 기준 표본 시작 위치(ms) 목록. 짧은 파일(`DETECT_MIN_SECS` 이하)은 빈 목록이다.
pub(super) fn sample_offsets_ms(duration_secs: u64) -> Vec<u64> {
    if duration_secs <= DETECT_MIN_SECS {
        return Vec::new();
    }
    SAMPLE_PERCENTS
        .iter()
        .map(|p| duration_secs * 1000 * p / 100)
        .collect()
}

/// stderr 에서 `auto-detected language: <code> (p = <float>)` 줄을 찾아 첫 번째 유효한 것을 돌려준다.
/// 줄이 없거나, 코드·확신도 형식이 틀리면 `None` (CRLF·BOM 허용). 코드는 외부 프로세스 출력이므로 소문자
/// 2~3자만 받는다 - 이 값이 이후 `-l` 인자로 쓰인다.
pub fn parse_detected_language(stderr: &str) -> Option<Detection> {
    stderr
        .trim_start_matches('\u{feff}')
        .lines()
        .find_map(parse_line)
}

fn parse_line(line: &str) -> Option<Detection> {
    let rest = line[line.find(MARKER)? + MARKER.len()..].trim();
    let (code, tail) = rest.split_once(char::is_whitespace)?;
    if !(2..=3).contains(&code.len()) || !code.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    let num = tail
        .trim()
        .strip_prefix('(')?
        .trim_start()
        .strip_prefix('p')?
        .trim_start()
        .strip_prefix('=')?
        .split(')')
        .next()?
        .trim();
    let prob: f64 = num.parse().ok()?;
    if !prob.is_finite() || !(0.0..=1.0).contains(&prob) {
        return None;
    }
    Some(Detection {
        lang: code.to_string(),
        prob,
    })
}

/// 표본 투표. `None` = 결정 못 함(표본 없음) -> 호출자가 `auto` 로 되돌린다.
///
/// - 확신도 `MIN_CONFIDENCE` 미만 표본은 버리고, 남은 표본은 언어별 확신도 합이 가장 큰 언어를 고른다
/// - 남은 표본이 없으면 확신도가 가장 큰 단일 표본의 언어
/// - 동점은 언어 코드가 앞선 쪽 (결정적)
pub fn vote(samples: &[Detection]) -> Option<String> {
    let mut sums: BTreeMap<&str, f64> = BTreeMap::new();
    for s in samples.iter().filter(|s| s.prob >= MIN_CONFIDENCE) {
        *sums.entry(s.lang.as_str()).or_default() += s.prob;
    }
    // BTreeMap 은 코드 순으로 순회하고 `>` 만 갱신하므로 동점이면 앞선 코드가 남는다.
    let mut best: Option<(&str, f64)> = None;
    for (lang, sum) in sums {
        if best.is_none_or(|(_, b)| sum > b) {
            best = Some((lang, sum));
        }
    }
    if let Some((lang, _)) = best {
        return Some(lang.to_string());
    }
    let mut top: Option<&Detection> = None;
    for s in samples {
        let better = top.is_none_or(|t| s.prob > t.prob || (s.prob == t.prob && s.lang < t.lang));
        if better {
            top = Some(s);
        }
    }
    top.map(|s| s.lang.clone())
}

#[cfg(test)]
mod tests {
    //! 분류: Happy / Boundary / Validation. 픽스처는 동봉 whisper-cli 의 실제 출력 줄이다.
    use super::*;

    const REAL: &str = "main: processing 'x.wav' (80000 samples, 5.0 sec)\n\nwhisper_full_with_state: auto-detected language: ja (p = 0.991373)\n\nwhisper_print_timings: ...\n";

    fn d(lang: &str, prob: f64) -> Detection {
        Detection {
            lang: lang.into(),
            prob,
        }
    }

    #[test]
    fn t_stt_detect_01_parses_real_line() {
        let got = parse_detected_language(REAL).unwrap();
        assert_eq!(got.lang, "ja");
        assert!((got.prob - 0.991373).abs() < 1e-9);
    }

    #[test]
    fn t_stt_detect_02_missing_line_is_none() {
        assert_eq!(parse_detected_language(""), None);
        assert_eq!(
            parse_detected_language("whisper_init: loading model\n"),
            None
        );
    }

    #[test]
    fn t_stt_detect_03_malformed_p_or_code_is_none() {
        for bad in [
            "auto-detected language: ja",
            "auto-detected language: ja (p = )",
            "auto-detected language: ja (p = abc)",
            "auto-detected language: ja (p = NaN)",
            "auto-detected language: ja (p = 1.5)",
            "auto-detected language: ja (p = -0.1)",
            "auto-detected language: JA (p = 0.9)",
            "auto-detected language: j (p = 0.9)",
            "auto-detected language: jaaa (p = 0.9)",
            "auto-detected language: ../ (p = 0.9)",
            "auto-detected language:",
        ] {
            assert_eq!(parse_detected_language(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn t_stt_detect_04_first_valid_of_multiple_lines() {
        let s = "auto-detected language: xx (p = oops)\nauto-detected language: ko (p = 0.8)\nauto-detected language: en (p = 0.9)\n";
        assert_eq!(parse_detected_language(s).unwrap().lang, "ko");
    }

    #[test]
    fn t_stt_detect_05_bom_and_crlf() {
        let s =
            "\u{feff}x\r\nwhisper_full_with_state: auto-detected language: en (p = 0.571140)\r\n";
        let got = parse_detected_language(s).unwrap();
        assert_eq!((got.lang.as_str(), got.prob), ("en", 0.571140));
    }

    #[test]
    fn t_stt_vote_01_majority_ja_beats_intro_en() {
        let s = [d("en", 0.57), d("ja", 0.99), d("ja", 0.98)];
        assert_eq!(vote(&s).as_deref(), Some("ja"));
    }

    #[test]
    fn t_stt_vote_02_all_below_threshold_picks_highest_single() {
        let s = [d("en", 0.3), d("ja", 0.45), d("ko", 0.2)];
        assert_eq!(vote(&s).as_deref(), Some("ja"));
    }

    #[test]
    fn t_stt_vote_02_low_confidence_samples_are_dropped_when_others_exist() {
        // 낮은 확신도 두 개의 합(0.9)이 확실한 하나(0.6)보다 커도 버려진다
        let s = [d("en", 0.45), d("en", 0.45), d("ko", 0.6)];
        assert_eq!(vote(&s).as_deref(), Some("ko"));
    }

    #[test]
    fn t_stt_vote_03_tie_is_deterministic() {
        let a = [d("ko", 0.8), d("ja", 0.8)];
        let b = [d("ja", 0.8), d("ko", 0.8)];
        assert_eq!(vote(&a).as_deref(), Some("ja"));
        assert_eq!(vote(&b).as_deref(), Some("ja"));
        let low = [d("ko", 0.4), d("ja", 0.4)];
        assert_eq!(vote(&low).as_deref(), Some("ja"));
    }

    #[test]
    fn t_stt_vote_04_no_samples_is_none() {
        assert_eq!(vote(&[]), None);
    }

    #[test]
    fn t_stt_vote_05_offsets_short_file_has_none_and_long_is_10_30_50_percent() {
        assert!(sample_offsets_ms(0).is_empty());
        assert!(sample_offsets_ms(DETECT_MIN_SECS).is_empty());
        assert_eq!(sample_offsets_ms(100), vec![10_000, 30_000, 50_000]);
        let long = sample_offsets_ms(9_000);
        assert_eq!(long, vec![900_000, 2_700_000, 4_500_000]);
        // 창이 파일 끝을 넘지 않는다
        assert!(
            sample_offsets_ms(91)
                .iter()
                .all(|o| o + WINDOW_MS <= 91_000)
        );
    }
}
