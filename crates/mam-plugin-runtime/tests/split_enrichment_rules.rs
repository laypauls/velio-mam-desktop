//! 분리 이관 `split_enrichment` 규칙 변형 (T-psplit-07 ~ 11) + 롤백 현재 동작 문서화(T-proll-01) — 실제 SQLite·실제 설치 흐름·실제 설정 파일.
//!
//! 분류: Business rule(사용자 설치본은 복사만·켜기 조건·대체 원천 우선순위) / External(설정 파일 쓰기 실패 → 표지 없음·동의 미이동 → 재시도 성공) /
//! Boundary(tmdb 미설치 → 연기) / Validation(앱 롤백 뒤 손상된 설치본은 Broken 으로 남고 시작은 계속된다)

use crate::common_rt::{EN, copy_dir};
use crate::common_split::*;

use std::fs;
use std::path::Path;

use mam_plugin_manifest::parse_jsonc;
use mam_plugin_runtime::{Permission, PluginStatus};

fn read_settings(w: &World, id: &str) -> serde_json::Value {
    parse_jsonc(&fs::read_to_string(settings_path(&w.rt, id)).unwrap()).unwrap()
}

#[test]
fn t_psplit_07_a_user_installed_series_mapper_is_copy_only_no_revoke_no_adopt_no_auto_enable() {
    // Arrange — 사용자가 직접 설치한 3.0.0(출처 user) + 동의 + 데이터, 동봉 루트에는 4.0.0 과 tmdb
    let rt = crate::common_rt::Rt::with(None, "0.2.0");
    let dir = rt.src_root.join("mine").join("sm3");
    copy_plugin(&sm3_dir(), &dir);
    rt.rt
        .install(
            &dir,
            SM,
            "3.0.0",
            vec!["asset.read.metadata".into(), "asset.read.location".into()],
            EN,
        )
        .unwrap();
    rt.exec(&format!(
        "INSERT INTO settings (key, value) VALUES ('plugin_meta_consent:{SM}', '{{\"v\":1,\"source\":\"tmdb\",\"at\":{CONSENT_AT}}}');
         UPDATE settings SET value = '[\"asset.read.location\",\"asset.read.metadata\",\"meta.tmdb\"]' WHERE key = 'plugin_granted:{SM}'"
    ));
    rt.rt.reload_granted(SM).unwrap();
    let w = World {
        root: rt.src_root.join("bundled"),
        rt,
    };
    write_settings(&w.rt, SM, SM_SETTINGS);
    seed_old_data(&w);
    w.upgrade(true);
    let (links, cache) = (w.links(SM), w.cache(SM));

    // Act
    w.reconcile();

    // Assert — 동의·키는 E 로 복사됐지만 series-mapper 의 동의·허용·연결·캐시·요청은 그대로(그 사본은 계속 자기 TMDB 경로를 쓴다)
    assert_eq!(
        w.info(SM).version,
        "3.0.0",
        "사용자 설치본은 동봉 4.0.0 이 덮지 않는다"
    );
    assert!(w.row("plugin_meta_consent", E).is_some(), "동의 복사");
    assert!(w.info(E).granted.contains(&Permission::MetaTmdb));
    assert!(
        w.row("plugin_meta_consent", SM).is_some(),
        "원본 동의는 해제하지 않는다"
    );
    assert!(
        w.info(SM).granted.contains(&Permission::MetaTmdb),
        "원본 허용도 유지"
    );
    assert_eq!(read_settings(&w, E)["tmdbApiKey"], SECRET, "키 복사");
    assert!(!w.info(E).enabled, "E 는 자동으로 켜지 않는다");
    assert_eq!(
        w.links(SM),
        links,
        "연결 행은 채택하지 않는다 (작성자 NULL 유지)"
    );
    assert!(w.links(SM).iter().all(|l| l.4.is_none()));
    assert_eq!(w.cache(SM), cache);
    assert!(w.cache(E).is_empty(), "캐시도 복사하지 않는다");
    assert_eq!(
        (
            w.count_of("tmdb_requests", SM),
            w.count_of("tmdb_waiters", SM)
        ),
        (2, 1)
    );
    let m = w.marker().expect("marker");
    assert_eq!(
        (
            m["consent"].as_bool(),
            m["settings"].as_bool(),
            m["enabled"].as_bool(),
            m["adopted"].as_i64(),
            m["cache"].as_i64()
        ),
        (Some(true), Some(true), Some(false), Some(0), Some(0))
    );
}

#[test]
fn t_psplit_08_settings_file_failure_leaves_no_marker_and_does_not_move_consent_then_a_retry_succeeds()
 {
    // Arrange — E 의 설정 파일 자리에 폴더가 있어 쓰기가 실패한다
    let w = old_app(Old::default());
    seed_old_data(&w);
    w.upgrade(true);
    fs::create_dir_all(settings_path(&w.rt, E)).unwrap();

    // Act 1
    w.reconcile();

    // Assert 1 — 표지 없음, 동의·허용·켜기·연결 채택 모두 이동하지 않았다 (키 없는 동의 상태를 만들지 않는다)
    assert_eq!(w.marker(), None);
    assert_eq!(w.row("plugin_meta_consent", E), None);
    assert!(
        w.row("plugin_meta_consent", SM).is_some(),
        "원본 동의는 그대로"
    );
    assert!(!w.info(E).enabled);
    assert!(!w.info(E).granted.contains(&Permission::MetaTmdb));
    assert!(w.links(SM).iter().all(|l| l.4.is_none()));
    assert!(w.cache(E).is_empty());

    // Act 2 — 원인을 치우고 다시 시작한다
    fs::remove_dir_all(settings_path(&w.rt, E)).unwrap();
    w.reconcile();

    // Assert 2 — 이관 완료
    assert!(w.marker().is_some());
    assert!(
        w.row("plugin_meta_consent", E).is_some() && w.row("plugin_meta_consent", SM).is_none()
    );
    assert_eq!(read_settings(&w, E)["tmdbApiKey"], SECRET);
    assert!(w.info(E).enabled);
    assert_eq!(w.cache(E).len(), 3);
}

#[test]
fn t_psplit_09_tmdb_not_installed_defers_without_a_marker_and_completes_when_it_appears() {
    // Arrange — 동봉 루트에 tmdb 폴더가 없다 (구 호환 구성)
    let w = old_app(Old::default());
    seed_old_data(&w);
    w.upgrade(false);

    // Act 1
    w.reconcile();

    // Assert 1 — 연기: 표지·E 설치 없음, series-mapper 의 동의는 그대로(B4 가 허용만 뺐다)
    assert_eq!(w.marker(), None);
    assert!(w.rt.rt.list(EN).iter().all(|p| p.id != E));
    assert!(w.row("plugin_meta_consent", SM).is_some());
    assert_eq!(w.cache(E).len(), 0);
    assert!(w.links(SM).iter().all(|l| l.4.is_none()));

    // Act 2 — tmdb 가 동봉에 나타난 다음 시작
    w.upgrade(true);
    w.reconcile();

    // Assert 2
    assert!(w.marker().is_some());
    assert!(w.info(E).enabled && w.row("plugin_meta_consent", E).is_some());
    assert_eq!(
        w.links(SM)
            .iter()
            .filter(|l| l.4.as_deref() == Some(E))
            .count(),
        6
    );
}

#[test]
fn t_psplit_10_enable_condition_needs_consent_and_enabled_series_mapper_and_no_other_enricher() {
    // (a) 동의는 있었지만 series-mapper 가 꺼져 있었다 → 켜지 않는다 (동의는 옮긴다)
    let a = old_app(Old {
        consent: true,
        enabled: false,
    });
    a.upgrade(true);
    a.reconcile();
    assert!(!a.info(SM).enabled && !a.info(E).enabled);
    assert!(a.row("plugin_meta_consent", E).is_some());
    assert_eq!(a.marker().unwrap()["enabled"], false);

    // (b) 켜져 있었지만 동의가 없었다 → 켜지 않는다, 동의 행도 만들지 않는다
    let b = old_app(Old {
        consent: false,
        enabled: true,
    });
    b.upgrade(true);
    b.reconcile();
    assert!(b.info(SM).enabled && !b.info(E).enabled);
    assert_eq!(b.row("plugin_meta_consent", E), None);
    assert!(!b.info(E).granted.contains(&Permission::MetaTmdb));
    let m = b.marker().unwrap();
    assert_eq!(
        (m["consent"].as_bool(), m["enabled"].as_bool()),
        (Some(false), Some(false))
    );

    // (c) 동의·켜짐이 다 있어도 다른 켜진 플러그인이 같은 (series, tmdb) 보강을 이미 맡고 있으면 켜지 않는다
    let c = old_app(Old::default());
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("jobs")
        .join("enrich_e");
    let other = c.rt.src_root.join("mine").join("enrich1");
    copy_dir(&from, &other);
    c.rt.rt
        .install(&other, "com.example.enrich1", "1.0.0", vec![], EN)
        .unwrap();
    assert!(c.info("com.example.enrich1").enabled);
    c.upgrade(true);
    c.reconcile();
    assert!(!c.info(E).enabled, "다른 보강자가 켜져 있다");
    assert!(
        c.info("com.example.enrich1").enabled,
        "기존 보강자는 건드리지 않는다"
    );
    assert!(c.row("plugin_meta_consent", E).is_some(), "동의는 옮긴다");
    assert_eq!(c.marker().unwrap()["enabled"], false);
}

#[test]
fn t_psplit_11_retired_tmdb_mapper_file_is_the_fallback_source_and_series_mapper_file_wins() {
    // Arrange — series-mapper 파일은 빈 키 + 언어만, 은퇴한 tmdb-mapper 파일에는 실제 키·언어·신뢰도
    let w = old_app(Old::default());
    write_settings(
        &w.rt,
        SM,
        "{ \"tmdbApiKey\": \"\", \"language\": \"ja-JP\" }",
    );
    write_settings(
        &w.rt,
        OLD_TMDB_MAPPER,
        "{ \"tmdbApiKey\": \"SECRET-KEY-0123456789abcdef\", \"language\": \"ko-KR\", \"minConfidence\": 0.7, \"excludeFolders\": [\"P\"] }",
    );
    w.upgrade(true);

    // Act
    let log = reconcile_logged(&w);

    // Assert — 키는 빈 값이 아닌 쪽(tmdb-mapper)에서, 언어는 series-mapper 파일이 우선, 없는 신뢰도는 tmdb-mapper 에서. 폴더 제외는 가지 않는다
    let v = read_settings(&w, E);
    assert_eq!(v["tmdbApiKey"], SECRET);
    assert_eq!(v["language"], "ja-JP");
    assert_eq!(v["minConfidence"], 0.7);
    assert!(v.get("excludeFolders").is_none());
    assert!(!log.contains(SECRET));
    assert_eq!(w.marker().unwrap()["settings"], true);

    // Arrange 2 — series-mapper 파일이 아예 없다 (3.0.0 을 건너뛰고 tmdb-mapper 에서 올라온 사용자)
    let w2 = old_app(Old::default());
    fs::remove_file(settings_path(&w2.rt, SM)).unwrap();
    write_settings(
        &w2.rt,
        OLD_TMDB_MAPPER,
        "{ \"tmdbApiKey\": \"SECRET-KEY-0123456789abcdef\", \"episodeTitles\": false }",
    );
    w2.upgrade(true);

    // Act 2
    w2.reconcile();

    // Assert 2
    let v2 = read_settings(&w2, E);
    assert_eq!(
        (v2["tmdbApiKey"].as_str(), v2["episodeTitles"].as_bool()),
        (Some(SECRET), Some(false))
    );
    assert!(w2.info(E).enabled);
}

#[test]
fn t_proll_01_an_installed_4_0_0_that_became_unreadable_stays_broken_next_to_an_older_bundled_3_0_0_and_startup_continues()
 {
    // 문서화(현재 동작 고정, 명세 §1.2 (b')): 구 앱은 새 매니페스트를 못 읽어 설치본을 Broken 으로 두고, 설치 버전이 더 높아 동봉 3.0.0 으로 덮지 않는다.
    // 실제 롤백 경로는 V39 `SchemaTooNew`·적용 전 백업 자동 복구가 막는다 — 여기서는 "읽을 수 없는 더 높은 설치본" 으로 구 앱 상황을 재현한다.
    // Arrange — 4.0.0 설치 후 설치본의 매니페스트가 읽히지 않게 되고(구 앱의 deny_unknown_fields 와 같은 결과), 앱이 다시 시작된다
    let mut w = old_app(Old {
        consent: false,
        enabled: true,
    });
    w.upgrade(true);
    w.reconcile();
    assert_eq!(w.info(SM).version, "4.0.0");
    let installed = w.row("plugin_installed", SM);
    let manifest = w.rt.plugins_dir.join(SM).join("4.0.0").join("plugin.json");
    fs::write(&manifest, "{ \"apiVersion\": 1, \"id\": ").unwrap();
    w.rt.reboot(None, "0.2.0");
    assert_eq!(
        w.info(SM).status,
        PluginStatus::Broken,
        "precondition: unreadable installed manifest"
    );

    // Act — 구 앱의 동봉 폴더는 3.0.0 뿐이다
    let old_root = w.rt.src_root.join("old-bundled");
    copy_plugin(&sm3_dir(), &old_root.join("series-mapper"));
    let changed = w.rt.rt.reconcile_bundled(&old_root);

    // Assert — 바뀐 것 없음(Broken 유지), 설치 행·켬 상태 보존, 시작은 계속된다(다른 플러그인 목록 조회 가능)
    assert_eq!(changed, 0);
    assert_eq!(w.info(SM).status, PluginStatus::Broken);
    assert_eq!(
        w.row("plugin_installed", SM),
        installed,
        "설치 행은 4.0.0 그대로"
    );
    assert_eq!(w.row("plugin_enabled", SM).as_deref(), Some("true"));
    assert!(!w.rt.rt.list(EN).is_empty());
}
