//! 구간 검색 — BM25 상위 N, 허용 자산 집합을 **상위 N 선택 단계 안에서** 적용한다 (db.md §4: 상위 N 뒤 필터는 누락을 만든다).

use std::cmp::Reverse;
use std::collections::HashSet;
use std::sync::Arc;

use tantivy::collector::{FilterCollector, TopDocs};
use tantivy::query::{BooleanQuery, EmptyQuery, Occur, Query, TermQuery};
use tantivy::schema::{IndexRecordOption, OwnedValue, Value};
use tantivy::{DocAddress, DocId, Score, SegmentReader, TantivyDocument, Term};

use super::SegmentHit;
use super::handle::SegmentHandle;
use super::schema::SegFields;
use crate::analyzer::{Kind, tokenize};
use crate::error::{Result, SearchError};

/// 상위 N 선택 키 (점수 비트 = 양수 f32 는 비트 순서가 값 순서, asset_id·seq 는 작을수록 앞)
type SortKey = (u32, Reverse<u64>, Reverse<u64>);

/// 질의 단어별 형태소 토큰 — 분석 후 토큰이 없는 단어(기호·조사뿐)는 버린다. 단어끼리는 AND, 단어 안 토큰도 AND.
fn query_words(text: &str) -> Result<Vec<Vec<String>>> {
    let mut words = Vec::new();
    for w in text.split_whitespace() {
        let toks: Vec<String> = tokenize(Kind::KoreanQuery, w)?
            .into_iter()
            .map(|(t, _, _)| t)
            .collect();
        if !toks.is_empty() {
            words.push(toks);
        }
    }
    Ok(words)
}

/// 하이라이트용 질의 토큰 집합 (모든 단어의 토큰 합집합).
pub fn query_token_set(text: &str) -> Result<HashSet<String>> {
    Ok(query_words(text)?.into_iter().flatten().collect())
}

fn build_query(f: &SegFields, words: &[Vec<String>]) -> Box<dyn Query> {
    if words.is_empty() {
        return Box::new(EmptyQuery);
    }
    let term = |t: &str| -> Box<dyn Query> {
        Box::new(TermQuery::new(
            Term::from_field_text(f.text, t),
            IndexRecordOption::WithFreqs,
        ))
    };
    let clauses = words
        .iter()
        .map(|toks| {
            let q: Box<dyn Query> = if toks.len() == 1 {
                term(&toks[0])
            } else {
                Box::new(BooleanQuery::new(
                    toks.iter().map(|t| (Occur::Must, term(t))).collect(),
                ))
            };
            (Occur::Must, q)
        })
        .collect();
    Box::new(BooleanQuery::new(clauses))
}

/// `top_hits` 결과.
#[derive(Clone, Debug, Default)]
pub struct TopSegments {
    /// (점수 내림차순, asset_id, seq) 정렬
    pub hits: Vec<SegmentHit>,
    /// 상한 `n` 보다 히트가 더 있다 (정확히 `n` 개면 `false`)
    pub capped: bool,
}

fn u64_of(doc: &TantivyDocument, field: tantivy::schema::Field) -> u64 {
    doc.get_first(field)
        .and_then(|v| match OwnedValue::from(v) {
            OwnedValue::U64(n) => Some(n),
            _ => None,
        })
        .unwrap_or(0)
}

impl SegmentHandle {
    /// 질의에 맞는 상위 `n` 구간. `allowed` 가 false 인 자산의 구간은 상위 `n` 을 고르는 단계에서 탈락한다.
    /// 질의가 비었거나 쓸 수 있는 단어가 없으면 빈 결과, 색인이 없으면 `NotReady`.
    pub fn top_hits(
        &self,
        text: &str,
        allowed: Arc<dyn Fn(u64) -> bool + Send + Sync>,
        n: usize,
    ) -> Result<TopSegments> {
        if n == 0 {
            return Ok(TopSegments::default());
        }
        let words = query_words(text)?;
        let slot = self.read();
        let live = slot.live.as_ref().ok_or(SearchError::NotReady)?;
        if words.is_empty() {
            return Ok(TopSegments::default());
        }
        let query = build_query(&live.fields, &words);
        let searcher = live.reader.searcher();
        let pred = move |id: u64| allowed(id);
        let collector = FilterCollector::new(
            "asset_id".to_string(),
            pred,
            // 점수 -> asset_id 오름차순 -> seq 오름차순으로 **결정적**으로 상위 N 을 고른다 (경계 동점이 호출마다 달라지면 페이지가 어긋난다)
            TopDocs::with_limit(n.saturating_add(1)).tweak_score(|reader: &SegmentReader| {
                let col = |name: &str| {
                    reader
                        .fast_fields()
                        .u64(name)
                        .ok()
                        .map(|c| c.first_or_default_col(0))
                };
                let (ids, seqs) = (col("asset_id"), col("seq"));
                move |doc: DocId, score: Score| {
                    (
                        score.to_bits(),
                        Reverse(ids.as_ref().map_or(0, |c| c.get_val(doc))),
                        Reverse(seqs.as_ref().map_or(0, |c| c.get_val(doc))),
                    )
                }
            }),
        );
        let top: Vec<(SortKey, DocAddress)> = searcher.search(&query, &collector)?;
        let f = live.fields;
        let mut hits = Vec::with_capacity(top.len());
        for ((score_bits, _, _), addr) in &top {
            let doc: TantivyDocument = searcher.doc(*addr)?;
            let text = doc
                .get_first(f.text)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            hits.push(SegmentHit {
                asset_id: u64_of(&doc, f.asset_id),
                seq: u64_of(&doc, f.seq),
                start_ms: u64_of(&doc, f.start_ms),
                end_ms: u64_of(&doc, f.end_ms),
                text,
                score: f32::from_bits(*score_bits),
            });
        }
        hits.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then(a.asset_id.cmp(&b.asset_id))
                .then(a.seq.cmp(&b.seq))
        });
        hits.truncate(n);
        Ok(TopSegments {
            // n+1 번째가 있어야 "더 있다" - 정확히 n 개면 잘린 것이 아니다
            capped: top.len() > n,
            hits,
        })
    }
}
