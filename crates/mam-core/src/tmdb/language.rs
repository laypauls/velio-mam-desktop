//! 앱 언어 → TMDB 언어 코드, 허용 목록 (명세 §5.4).

pub const ALLOWED: [&str; 6] = ["ko-KR", "en-US", "ja-JP", "de-DE", "es-ES", "fr-FR"];
pub const FALLBACK: &str = "en-US";

/// 허용 목록 안의 코드면 정적 문자열로 돌려준다 (대소문자 구분)
pub fn validate(lang: &str) -> Option<&'static str> {
    ALLOWED.iter().copied().find(|a| *a == lang)
}

/// 앱 언어(`ko`·`en`·… 또는 `ko-KR` 같은 태그) → TMDB 언어. 그 밖은 `en-US`
pub fn from_app(app_lang: &str) -> &'static str {
    let primary = app_lang
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match primary.as_str() {
        "ko" => "ko-KR",
        "ja" => "ja-JP",
        "de" => "de-DE",
        "es" => "es-ES",
        "fr" => "fr-FR",
        _ => FALLBACK,
    }
}
