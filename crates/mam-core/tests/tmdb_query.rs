//! 쿼리 가드·키·언어 시험 (T-tmdb-q-01, 언어 허용 목록)
//!
//! 분류: Validation(경로·파일 이름·제어문자·길이 거부) / Boundary(100자) / Business rule(NFKC·공백 정규화 키 동일, 종류별 키 분리)

use mam_core::tmdb::language;
use mam_core::tmdb::query::{
    QueryReject, detail_key, normalize, search_key, season_key, validate_query,
};
use mam_db::tmdb::MediaType;

#[test]
fn t_tmdb_q_01_query_guard_rejects_paths_file_names_control_chars_and_long_text() {
    // Arrange / Act / Assert: 거부
    let rejects: Vec<(String, QueryReject)> = vec![
        ("".into(), QueryReject::Empty),
        ("   \t\n ".into(), QueryReject::Empty),
        ("a/b".into(), QueryReject::PathLike),
        ("a\\b".into(), QueryReject::PathLike),
        ("C:".into(), QueryReject::PathLike),
        ("c:\\videos\\x".into(), QueryReject::PathLike),
        ("\\\\srv\\share".into(), QueryReject::PathLike),
        ("／full／width".into(), QueryReject::PathLike), // NFKC 로 `/` 가 된다
        ("movie.mkv".into(), QueryReject::FileName),
        ("Movie.MP4".into(), QueryReject::FileName),
        ("x.m2ts ".into(), QueryReject::FileName),
        ("show.2020.WEBM".into(), QueryReject::FileName),
        ("a".repeat(101), QueryReject::TooLong),
        ("bad\u{7}char".into(), QueryReject::ControlChar),
        ("nul\u{0}byte".into(), QueryReject::ControlChar),
    ];
    for (input, want) in rejects {
        assert_eq!(validate_query(&input), Err(want), "input {input:?}");
    }
    // 경계·허용: 100자, 확장자처럼 보이지만 미디어가 아님, 드라이브 문자 아닌 콜론
    assert!(validate_query(&"가".repeat(100)).is_ok());
    for ok in [
        "Re:Zero",
        "Mr. Robot",
        "show.2",
        "a.txt",
        "1917",
        "Fate/Zero".replace('/', " ").as_str(),
    ] {
        assert!(validate_query(ok).is_ok(), "should accept {ok:?}");
    }
}

#[test]
fn t_tmdb_q_01b_nfkc_and_whitespace_normalisation_gives_the_same_key() {
    let key = |s: &str| search_key("ko-KR", &normalize(&validate_query(s).unwrap()));
    let base = key("abc def");
    assert_eq!(key("Ａｂｃ   Def"), base);
    assert_eq!(key("  ABC\tdef \n"), base);
    assert_eq!(base, "s1:multi:ko-KR:abc def");
    assert_ne!(key("abc  deg"), base);
    // 언어가 다르면 다른 키
    assert_ne!(search_key("en-US", "abc def"), base);
}

#[test]
fn t_tmdb_q_02_keys_separate_tv_from_movie_and_languages() {
    assert_eq!(detail_key(MediaType::Tv, 1399, "ko-KR"), "d1:tv:1399:ko-KR");
    assert_ne!(
        detail_key(MediaType::Tv, 1399, "ko-KR"),
        detail_key(MediaType::Movie, 1399, "ko-KR")
    );
    assert_eq!(season_key(1399, 2, "en-US"), "n1:1399:2:en-US");
    // 가장 긴 형태도 테이블 CHECK(3..=320)를 넘지 않는다 — 100자(소문자 확장 최대 2배)
    let long = "İ".repeat(100);
    let norm = normalize(&validate_query(&long).unwrap());
    assert!(search_key("ko-KR", &norm).chars().count() <= 320);
}

#[test]
fn t_tmdb_lang_01_app_language_maps_to_the_allow_list() {
    for (app, want) in [
        ("ko", "ko-KR"),
        ("en", "en-US"),
        ("ja", "ja-JP"),
        ("de", "de-DE"),
        ("es", "es-ES"),
        ("fr", "fr-FR"),
        ("zh", "en-US"),
        ("", "en-US"),
        ("ko-KR", "ko-KR"),
        ("EN_us", "en-US"),
    ] {
        assert_eq!(language::from_app(app), want, "app {app:?}");
    }
    assert_eq!(language::validate("ja-JP"), Some("ja-JP"));
    for bad in ["ko", "ko-kr", "zh-CN", "", "en-US ", "../x"] {
        assert_eq!(language::validate(bad), None, "lang {bad:?}");
    }
}
