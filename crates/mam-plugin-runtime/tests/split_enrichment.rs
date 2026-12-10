//! 분리 이관 `split_enrichment` 본 흐름 (T-psplit-01 ~ 06, 12) — 실제 SQLite·실제 설치 흐름·실제 설정 파일·임시 동봉 루트.
//! 규칙 변형(사용자 설치본·실패 재시도·미설치 연기·켜기 조건·대체 원천)은 `split_enrichment_rules.rs`.
//!
//! 분류: Happy(동의·키 이동 + 표지) / Business rule(사용자 고정 보존·자동 채택·캐시 복사·요청/대기자 삭제) / Concurrency(2회째 무변경) /
//! Security(키는 로그에 없다) / Boundary(만료 시각·세 시각 유지, 포스터 NULL).

use crate::common_rt::snapshot;
use crate::common_split::*;

use mam_plugin_manifest::parse_jsonc;
use mam_plugin_runtime::{ChangeReason, Permission, SecretState};
use serde_json::json;

/// 이관 직전 상태(3.0.0 + 데이터)에서 4.0.0 동봉 + tmdb 로 올린 세계
fn upgraded() -> World {
    let w = old_app(Old::default());
    seed_old_data(&w);
    w.upgrade(true);
    w
}

#[test]
fn t_psplit_01_consent_key_and_enable_move_with_a_marker_and_the_second_run_changes_nothing() {
    // Arrange — 3.0.0 사용자: 켜짐 + TMDB 동의(at=1234) + 키·설정이 있는 파일
    let w = upgraded();
    assert!(w.info(SM).enabled && w.info(SM).granted.contains(&Permission::MetaTmdb));
    let sm_file = snapshot(settings_path(&w.rt, SM).parent().unwrap());

    // Act
    w.reconcile();

    // Assert — 동의는 같은 시각으로 E 에 있고 series-mapper 에서는 사라졌다, 허용도 따라 이동
    assert_eq!(
        w.row("plugin_meta_consent", E).as_deref(),
        Some(format!("{{\"v\":1,\"source\":\"tmdb\",\"at\":{CONSENT_AT}}}").as_str())
    );
    assert_eq!(w.row("plugin_meta_consent", SM), None);
    assert!(w.info(E).granted.contains(&Permission::MetaTmdb));
    assert!(!w.info(SM).granted.contains(&Permission::MetaTmdb));
    assert_eq!(w.info(SM).version, "4.0.0");
    assert!(
        w.info(SM).enabled,
        "series-mapper 는 켜진 채 업그레이드된다"
    );
    // Assert — Q7: 동의가 있었고 켜져 있었으므로 E 가 켜졌다 (알림·훅 포함)
    assert!(w.info(E).enabled);
    assert_eq!(w.row("plugin_enabled", E).as_deref(), Some("true"));
    assert!(w.rt.hooks.enabled.lock().unwrap().iter().any(|p| p == E));
    assert!(
        w.rt.events()
            .contains(&(E.to_owned(), ChangeReason::Enabled))
    );
    // Assert — 설정 파일: 5개 키가 E 의 사용자 파일로(템플릿 위), `excludeFolders`·`aliases` 는 가지 않는다. 비밀은 "set"
    let v = parse_jsonc(&std::fs::read_to_string(settings_path(&w.rt, E)).unwrap()).unwrap();
    assert_eq!(v["tmdbApiKey"], SECRET);
    assert_eq!(v["language"], "ja-JP");
    assert_eq!(v["minConfidence"], 0.8);
    assert_eq!(v["excludeTitlePatterns"], json!(["^fc2"]));
    assert_eq!(v["episodeTitles"], false);
    assert!(v.get("excludeFolders").is_none() && v.get("aliases").is_none());
    assert_eq!(
        w.rt.rt.settings_status(E).unwrap().secrets["tmdbApiKey"],
        SecretState::Set
    );
    assert!(
        !w.rt.rt.settings_status(E).unwrap().changed_since_last_run,
        "이관만으로 '설정 변경' 배너가 뜨지 않는다"
    );
    assert_eq!(
        snapshot(settings_path(&w.rt, SM).parent().unwrap()),
        sm_file,
        "원본 설정 파일은 그대로"
    );
    // Assert — 표지: 정수 키 없이 요약만
    let m = w.marker().expect("marker");
    let mut keys: Vec<String> = m.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "adopted", "at", "cache", "consent", "enabled", "into", "settings", "v"
        ]
    );
    assert_eq!(
        (
            m["v"].as_i64(),
            m["into"].as_str(),
            m["consent"].as_bool(),
            m["settings"].as_bool(),
            m["enabled"].as_bool()
        ),
        (Some(1), Some(E), Some(true), Some(true), Some(true))
    );
    assert_eq!(
        (m["adopted"].as_i64(), m["cache"].as_i64()),
        (Some(6), Some(3))
    );

    // Act 2 — 앱을 다시 시작한 것과 같다 (사용자가 복사된 캐시 한 행과 E 의 동의를 지운 뒤)
    w.rt.exec(&format!(
        "DELETE FROM tmdb_cache WHERE cache_key = 's1:multi:ko-KR:alpha' AND plugin_ref = (SELECT plugin_ref FROM plugins WHERE plugin_id = '{E}');
         DELETE FROM settings WHERE key = 'plugin_meta_consent:{E}'"
    ));
    let (marker_before, settings_before) = (
        w.rt.setting(MARKER),
        std::fs::read_to_string(settings_path(&w.rt, E)).unwrap(),
    );
    let events_before = w.rt.events().len();
    w.reconcile();

    // Assert 2 — 표지가 그대로이고 아무것도 되살아나지 않는다
    assert_eq!(w.rt.setting(MARKER), marker_before);
    assert_eq!(
        w.row("plugin_meta_consent", E),
        None,
        "2회째는 동의를 다시 옮기지 않는다"
    );
    assert_eq!(w.cache(E).len(), 2);
    assert_eq!(
        std::fs::read_to_string(settings_path(&w.rt, E)).unwrap(),
        settings_before
    );
    assert_eq!(w.rt.events().len(), events_before, "알림도 없다");
}

#[test]
fn t_psplit_02_user_pinned_links_keep_their_count_values_and_have_no_writer() {
    // Arrange
    let w = upgraded();
    let before: Vec<_> = w.links(SM).into_iter().filter(|l| l.1 == "user").collect();
    assert_eq!(before.len(), 3);

    // Act
    w.reconcile();

    // Assert — 사용자 고정은 행 수·값 그대로, 작성자(enrich_plugin_ref)는 NULL 로 남는다
    let after: Vec<_> = w.links(SM).into_iter().filter(|l| l.1 == "user").collect();
    assert_eq!(after, before);
    assert!(after.iter().all(|l| l.4.is_none()));
    assert_eq!(w.links(SM).len(), 9, "연결 행은 하나도 사라지지 않는다");
}

#[test]
fn t_psplit_03_auto_links_of_every_state_are_adopted_by_the_enricher() {
    // Arrange
    let w = upgraded();

    // Act
    w.reconcile();

    // Assert — auto 6건(linked 4 + review 1 + unlinked 1)의 작성자가 tmdb, 값은 그대로
    let autos: Vec<_> = w.links(SM).into_iter().filter(|l| l.1 == "auto").collect();
    assert_eq!(autos.len(), 6);
    assert!(autos.iter().all(|l| l.4.as_deref() == Some(E)), "{autos:?}");
    assert_eq!(
        autos
            .iter()
            .find(|l| l.0 == "r0")
            .map(|l| (l.2.as_str(), l.3)),
        Some(("review", Some(3000)))
    );
    assert_eq!(
        autos
            .iter()
            .find(|l| l.0 == "n0")
            .map(|l| (l.2.as_str(), l.3)),
        Some(("unlinked", None))
    );
    // E 자신의 노드 소유 행은 없다 (소유자는 series-mapper 그대로)
    assert!(w.links(E).is_empty());
}

#[test]
fn t_psplit_04_cache_is_copied_with_null_posters_and_unchanged_times_and_the_source_keeps_its_rows()
{
    // Arrange
    let w = upgraded();
    let source_before = w.cache(SM);
    assert_eq!(source_before.len(), 3);
    assert!(
        source_before.iter().any(|c| c.2.is_some()),
        "사전 조건: 포스터가 있는 행"
    );

    // Act
    w.reconcile();

    // Assert — 키·종류·세 시각 같고 포스터만 NULL (만료 시각을 유지해 180일 약관을 지킨다), 원본 행은 그대로
    let copied = w.cache(E);
    assert_eq!(copied.len(), 3);
    for (c, s) in copied.iter().zip(&source_before) {
        assert_eq!((&c.0, &c.1, c.3, c.4, c.5), (&s.0, &s.1, s.3, s.4, s.5));
        assert_eq!(
            c.2, None,
            "포스터 id 는 복사하지 않는다 (이미지는 재다운로드)"
        );
    }
    assert_eq!(
        copied.iter().map(|c| c.5).collect::<Vec<_>>(),
        [500, 400, 300],
        "만료 시각 유지(키 순)"
    );
    assert_eq!(
        w.cache(SM),
        source_before,
        "원본 캐시는 롤백·정리 대비로 남는다"
    );
    // not_found 행의 본문 없음(CHECK)도 그대로 옮겨졌다
    assert_eq!(w.rt.count(&format!(
        "SELECT COUNT(*) FROM tmdb_cache k JOIN plugins p ON p.plugin_ref = k.plugin_ref WHERE p.plugin_id = '{E}' AND k.status = 'not_found' AND k.body IS NULL"
    )), 1);
}

#[test]
fn t_psplit_05_series_mapper_requests_and_waiters_are_deleted_and_nothing_else() {
    // Arrange
    let w = upgraded();
    assert_eq!(
        (
            w.count_of("tmdb_requests", SM),
            w.count_of("tmdb_waiters", SM)
        ),
        (2, 1)
    );
    let assets = w.rt.count("SELECT COUNT(*) FROM media_assets");

    // Act
    w.reconcile();

    // Assert — 파생 데이터만 지운다 (자산·연결·캐시는 유지)
    assert_eq!(
        (
            w.count_of("tmdb_requests", SM),
            w.count_of("tmdb_waiters", SM)
        ),
        (0, 0)
    );
    assert_eq!(w.rt.count("SELECT COUNT(*) FROM media_assets"), assets);
    assert_eq!(w.links(SM).len(), 9);
    assert_eq!(w.cache(SM).len(), 3);
}

#[test]
fn t_psplit_06_no_secret_in_the_captured_logs_during_the_whole_split() {
    // Arrange
    let w = upgraded();

    // Act — 이관 전 과정(설정 파일 읽기·병합·DB·메모리 갱신)의 로그를 전부 수집한다
    let log = reconcile_logged(&w);

    // Assert — 이관이 실제로 일어났고(로그에 완료 줄), 키 값이 없다. 설정 값(언어 등)도 싣지 않는다
    assert!(
        log.contains("enrichment split done"),
        "split must have run: {log}"
    );
    assert!(!log.contains(SECRET), "키가 로그에 없다");
    assert!(
        !log.contains("ja-JP") && !log.contains("^fc2"),
        "설정 값이 로그에 없다"
    );
    assert!(w.marker().is_some());
}

#[test]
fn t_psplit_12_a_fresh_install_with_nothing_to_move_writes_the_marker_and_installs_series_mapper_enabled()
 {
    // Arrange — 새 설치: 동봉 루트에 4.0.0 과 tmdb 만 있다 (이전 앱 없음)
    let rt = crate::common_rt::Rt::with(None, "0.2.0");
    let w = World {
        root: rt.src_root.join("bundled"),
        rt,
    };
    w.upgrade(true);

    // Act
    w.reconcile();

    // Assert — 옮길 것이 없어도 표지는 남고(다음 시작에 다시 보지 않는다), E 는 꺼진 채·권한 0, series-mapper 는 켜진 채
    let m = w.marker().expect("marker");
    assert_eq!(
        (
            m["consent"].as_bool(),
            m["settings"].as_bool(),
            m["enabled"].as_bool(),
            m["adopted"].as_i64(),
            m["cache"].as_i64()
        ),
        (Some(false), Some(false), Some(false), Some(0), Some(0))
    );
    assert!(!w.info(E).enabled && w.info(E).granted.is_empty());
    assert!(w.info(SM).enabled);
    assert_eq!(w.row("plugin_meta_consent", E), None);
    assert!(
        !settings_path(&w.rt, E).exists(),
        "옮길 값이 없으면 파일을 만들지 않는다"
    );
}

#[test]
fn t_psplit_13_the_split_notifies_the_enrichment_listener_and_the_last_notice_sees_the_moved_grant()
{
    // 분류: Business rule(분리가 상태를 바꾸면 TMDB 보수 패스를 앞당길 수 있게 알린다) / Concurrency(알림 순서 — 마지막 알림은 권한 갱신 뒤) /
    //       Validation(2회째는 무변경이라 알림 없음)
    // Arrange — 이관 직전 상태. 호스트가 워커 `kick_repair` 를 연결하는 자리에 기록 리스너를 건다
    let w = upgraded();
    let targets = w.rt.rt.gateway().enrich_targets();
    let grants = w.rt.rt.gateway().grants_handle();
    let seen: std::sync::Arc<std::sync::Mutex<Vec<bool>>> = Default::default();
    let rec = std::sync::Arc::clone(&seen);
    targets.set_change_listener(std::sync::Arc::new(move || {
        rec.lock()
            .unwrap()
            .push(grants.allows(E, Permission::MetaTmdb));
    }));

    // Act
    w.reconcile();

    // Assert — 알림이 있었고, 마지막 알림 시점에 E 의 `meta.tmdb` 허용이 이미 반영돼 있다 (이 순서가 깨지면 워커가 닫힌 게이트를 보고 알림을 소비한다)
    let after_split = seen.lock().unwrap().clone();
    assert!(!after_split.is_empty(), "split must notify the listener");
    assert_eq!(
        after_split.last(),
        Some(&true),
        "last notice comes after the grant refresh: {after_split:?}"
    );

    // Act 2 — 앱을 다시 시작한 것과 같다 (무변경)
    seen.lock().unwrap().clear();
    w.reconcile();

    // Assert 2 — 표지가 있어 이관은 건너뛰고 상태가 같으므로 알림이 없다
    assert!(
        seen.lock().unwrap().is_empty(),
        "an unchanged second run must not notify: {:?}",
        seen.lock().unwrap()
    );
}
