//! T-face-127~131 - 자동 묶기 임계값 설정 (`faces.groupThreshold`).
//! 분류: Business rule (기본값·앞으로만 적용·모두 삭제 시 유지) / Boundary (0.40·0.70·반올림) / Validation (범위 밖·NaN·잘못된 저장값) / Concurrency (재묶기 멱등).

#[path = "common/ai_env.rs"]
mod ai_env;
mod common;
#[path = "common/faces_env.rs"]
mod faces_env;

use faces_env::{DIM, FaceEnv, vec_of};
use mam_core::faces::*;
use mam_db::Priority;

fn on() -> FaceEnv {
    let e = FaceEnv::new();
    e.set_enabled(true);
    e
}

fn put_raw(e: &FaceEnv, value: &'static str) {
    e.ai.env
        .pool
        .write(Priority::High, move |c| {
            c.execute(
                "INSERT INTO settings (key, value) VALUES ('faces.groupThreshold', ?1)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                [value],
            )
            .map_err(mam_db::DbError::from)
        })
        .unwrap();
}

fn put(e: &FaceEnv, v: f64) {
    e.ai.env
        .pool
        .write(Priority::High, move |c| {
            set_group_threshold(c, v).map_err(mam_db::DbError::from)
        })
        .unwrap();
}

fn stored(e: &FaceEnv) -> f64 {
    e.ai.env.read(|c| group_threshold(c).unwrap())
}

fn rows(e: &FaceEnv) -> i64 {
    e.count("SELECT COUNT(*) FROM settings WHERE key = 'faces.groupThreshold'")
}

fn assignments(e: &FaceEnv) -> Vec<(i64, Option<i64>)> {
    e.ai.env.read(|c| {
        c.prepare("SELECT face_id, person_id FROM faces ORDER BY face_id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    })
}

/// `vec_of(0, 0.02)` 와 코사인이 정확히 `c` 인 단위 벡터
fn at_cos(c: f32) -> Vec<f32> {
    let d = vec_of(0, 0.02);
    let mut o = vec![0.0f32; DIM];
    o[5] = 1.0;
    let p: f32 = d.iter().zip(&o).map(|(a, b)| a * b).sum();
    for (x, y) in o.iter_mut().zip(&d) {
        *x -= p * y;
    }
    let n = o.iter().map(|x| x * x).sum::<f32>().sqrt();
    let s = (1.0 - c * c).sqrt();
    d.iter().zip(&o).map(|(a, b)| c * a + s * b / n).collect()
}

/// 지정한 벡터 하나를 가진 자산을 처리한다
fn process_vec(e: &FaceEnv, emb: Vec<f32>) -> i64 {
    let mut f = faces_env::face_at(0, None);
    f.embedding = emb;
    e.analyzer.script.lock().unwrap().push_back(Ok(vec![f]));
    let id = e.add("image");
    e.sched.enqueue_new_asset(id).unwrap();
    e.run_all();
    id
}

fn person_of_asset(e: &FaceEnv, asset: i64) -> Option<i64> {
    e.person_of(e.faces_of(asset)[0])
}

#[test]
fn t_face_127_threshold_defaults_to_055_when_missing_garbage_or_out_of_range_and_reads_create_no_row()
 {
    // Arrange
    let e = on();

    // Act / Assert: 행 없음 -> 기본값, 읽기는 행을 만들지 않는다
    assert_eq!(stored(&e), GROUP_THRESHOLD_DEFAULT);
    assert_eq!(GROUP_THRESHOLD_DEFAULT, 0.55);
    assert_eq!(rows(&e), 0);
    for bad in ["abc", "", "NaN", "inf", "0.39", "0.71", "-1", "5"] {
        put_raw(&e, bad);
        assert_eq!(stored(&e), GROUP_THRESHOLD_DEFAULT, "{bad:?}");
    }
    put_raw(&e, " 0.62 ");
    assert_eq!(stored(&e), 0.62);
}

#[test]
fn t_face_128_threshold_is_rounded_to_hundredths_accepts_both_bounds_and_rejects_the_rest() {
    // Arrange / Act / Assert: 반올림
    assert_eq!(normalize_group_threshold(0.553), Some(0.55));
    assert_eq!(normalize_group_threshold(0.556), Some(0.56));
    // 경계 포함
    assert_eq!(normalize_group_threshold(GROUP_THRESHOLD_MIN), Some(0.40));
    assert_eq!(normalize_group_threshold(GROUP_THRESHOLD_MAX), Some(0.70));
    // 범위 밖·숫자 아님
    for bad in [
        0.39,
        0.71,
        0.0,
        -0.5,
        1.0,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ] {
        assert_eq!(normalize_group_threshold(bad), None, "{bad}");
    }
    // 저장 -> 읽기
    let e = on();
    for v in [0.40, 0.70, 0.45, 0.55] {
        put(&e, normalize_group_threshold(v).unwrap());
        assert_eq!(stored(&e), v);
    }
    assert_eq!(rows(&e), 1);
}

#[test]
fn t_face_129_group_tick_uses_the_stored_threshold_and_applies_forward_only() {
    // Arrange: 코사인 0.50 인 얼굴 두 개 (0.45 와 0.55 사이)
    let e = on();
    process_vec(&e, vec_of(0, 0.02));
    process_vec(&e, at_cos(0.50));

    // Act / Assert: 기본값(0.55) 에서는 나뉜다
    let rep = e.hub.group_unassigned_configured().unwrap();
    assert_eq!((rep.new_persons, rep.grouped), (0, 0), "{rep:?}");
    assert_eq!(e.count("SELECT COUNT(*) FROM persons"), 0);

    // 0.45 로 바꾼 다음 묶기부터 묶인다
    put(&e, 0.45);
    e.hub.group_unassigned_configured().unwrap(); // 커서가 한 바퀴를 끝낸다
    let rep = e.hub.group_unassigned_configured().unwrap();
    assert_eq!((rep.new_persons, rep.grouped), (1, 2), "{rep:?}");
    let before = assignments(&e);
    assert!(before.iter().all(|(_, p)| p.is_some()));

    // 값을 올려도 이미 묶인 얼굴은 다시 판정하지 않는다
    put(&e, 0.70);
    e.hub.group_unassigned_configured().unwrap();
    let rep = e.hub.group_unassigned_configured().unwrap();
    assert_eq!((rep.new_persons, rep.joined), (0, 0), "{rep:?}");
    assert_eq!(before, assignments(&e));
}

#[test]
fn t_face_130_persist_reads_the_stored_threshold_at_save_time_not_the_default() {
    // Arrange: 같은 축 얼굴 3개로 인물 하나 (기본 임계값에서도 묶인다)
    let e = on();
    let seed: Vec<i64> = (0..3).map(|_| process_vec(&e, vec_of(0, 0.02))).collect();
    e.hub.group_unassigned_configured().unwrap();
    let pid = person_of_asset(&e, seed[0]).expect("seed person");

    // Act: 0.55 로 코사인 0.50 얼굴을 저장한 뒤, 0.45 로 낮추고 같은 코사인 얼굴을 저장
    // (낮은 값에서 먼저 합치면 대표 벡터가 움직여 뒤 얼굴의 코사인이 달라진다)
    put(&e, 0.55);
    let strict = process_vec(&e, at_cos(0.50));
    put(&e, 0.45);
    let loose = process_vec(&e, at_cos(0.50));

    // Assert: 낮은 값에서는 인물에 들어가고, 높은 값에서는 미분류, 앞서 묶인 얼굴은 그대로
    assert_eq!(person_of_asset(&e, loose), Some(pid));
    assert_eq!(person_of_asset(&e, strict), None);
    assert!(seed.iter().all(|a| person_of_asset(&e, *a) == Some(pid)));
}

#[test]
fn t_face_131_delete_all_keeps_the_threshold_but_clears_watermark_and_cursor() {
    // Arrange
    let e = on();
    put(&e, 0.62);
    process_vec(&e, vec_of(0, 0.02));
    e.hub.group_unassigned_configured().unwrap();

    // Act
    e.hub.delete_all(&e.sched).unwrap();

    // Assert
    assert_eq!(stored(&e), 0.62);
    assert_eq!(rows(&e), 1);
    assert_eq!(
        e.count(
            "SELECT COUNT(*) FROM settings WHERE key IN ('faces.watermark', 'faces.groupCursor')"
        ),
        0
    );
}
