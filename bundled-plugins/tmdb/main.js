/// <reference path="./plugin-api.d.ts" />
// @ts-check
// tmdb 1.0.0 — 구성의 1단 노드(시리즈·영화 제목)를 TMDB 작품에 연결하는 보강(enrichment) 플러그인. 호스트가 요청·캐시·키·동의를 맡고, 이 플러그인은 `meta.search` 로 **캐시만** 읽는다.
// 입력은 노드뿐이다(`node.key`·`node.title`·`node.attrs`) — 자산·경로·파일 이름·연도·폴더를 볼 수 없다. 호스트는 TMDB 동의(`meta.tmdb`)가 허용되고 플러그인이 켜져 있을 때만 이 provider 를 부르므로 `meta.status` 를 부르지 않는다.
// 반환: 캐시 미스(`unavailable`) → `{}`(판단 보류, 호스트가 캐시를 받은 뒤 다시 호출) · 연결 없음으로 판단 → `{ link: null }` · 연결 → `{ link: { source: 'tmdb', type, id, review? } }`.
// 3.0.0 의 series-mapper 안 TMDB 코드를 노드 단위로 옮긴 것이다(점수·동명·ID 태그 규칙 동일). `excludeFolders` 는 자산 단위 신호라 없어졌다.
// Enrichment plugin: links depth-1 structure nodes to TMDB works. Input is the node ONLY (key, title, attrs); never any asset, path, file name, year or folder. `meta.search` reads the host cache only
// and is called WITHOUT `assetId` (node scope). Cache miss → `{}`; decided no match → `{ link: null }`; match → `{ link: {...} }`. Ported from the 3.0.0 series-mapper TMDB code; `excludeFolders` is gone (per-asset signal).
//
// 모듈·타이머·Node API 가 없는 단일 파일 QuickJS 환경이라 한 파일로 둔다 (import 불가). Single file by necessity (no modules in the sandbox).

// =====================================================================================================
// ① RULES — 이 구역만 고쳐도 동작이 바뀐다 / Editing only this block changes behaviour
//    규칙(E7): 연결은 노드 입력(key·title)과 호스트 캐시만의 함수다 — 자산별 신호를 쓰지 않는다.
//    Rule (E7): the link depends ONLY on the node input (key, title) and the host cache.
// =====================================================================================================

const TMDB_RULES = {
  languages: ['ko-KR', 'en-US', 'ja-JP', 'de-DE', 'es-ES', 'fr-FR'],
  fallbackLanguage: 'en-US',
  // 점수 구간: ≥ minConfidence(설정, 기본 0.9) 자동 연결 · 0.7 이상은 확인 필요 · 그 아래는 연결 없음. 0.6 미만은 설정과 무관하게 연결하지 않는다.
  // Score bands: ≥ settings.minConfidence auto-link; ≥ 0.7 review; below → no link. Below 0.6 is never linked whatever the setting says.
  strongScore: 0.9,
  reviewScore: 0.7,
  floorScore: 0.6,
  defaultMinConfidence: 0.9,
  // 질의가 후보 제목에 포함될 때(유형 4)의 점수 범위 / score range when the query is contained in a candidate title
  containedMin: 0.7,
  containedMax: 0.8,
  maxId: 2147483647,
  maxQueryChars: 100,
  memoMax: 2000,
  limits: { patterns: 50, patternChars: 200 },

  // 코드형·비작품 제목(유형 2·7) — 소문자 제목에 적용. 맞으면 TMDB 로 보내지 않는다(`{ link: null }`).
  // Code-like / non-work titles (lowercased) — never sent to TMDB (`{ link: null }`).
  codeTitle: [
    /(?:^|[\s_-])fc2(?:[\s_-]?ppv)?[\s_-]?\d{4,}/,
    /(?:^|[\s_-])1pon(?:do)?(?:[\s_-]|$)/,
    /(?:^|[\s_-])(?:carib(?:bean)?(?:com)?(?:pr)?|heyzo|10musume|paco(?:pacomama)?|pacopacomama|tokyo[\s_-]?hot|hey[\s_-]?douga)(?:[\s_-]|$)/,
    /^[a-z]{2,6}-?\d{3,5}$/, //   품번 ABP-123 / ABP123
    /^\d{6}[\s_-]\d{2,3}(?:[\s_-][a-z0-9]+)?$/, // 날짜형 품번 010120_001
  ],
  // 편성 접두 제거(유형 3) — 제거한 결과가 너무 짧으면 원래 제목을 쓴다 / broadcast-slot prefixes (kept as-is if the rest is too short)
  prefix: [
    /^(?:월화|수목|금토|토일|주말|일일|평일|아침|저녁)\s?(?:드라마|연속극)\s+/,
    /^(?:KBS ?[12]?|MBC|SBS|JTBC|tvN|TV조선|채널 ?A|MBN|EBS ?[12]?|ENA|OCN|Mnet|iHQ)\s+(?:창사\s?)?(?:특집\s+)?/i,
  ],
  // 편성 접미 제거 — "일밤 2부", "… 특집" / broadcast-slot suffixes
  airSuffix: [/\s+\d{1,2}\s?부$/, /\s+(?:신년|추석|설|창사)?\s?특집$/],
  // 부가 영상 접미(유형 3): 떼고 부모 작품으로 검색하되 결과는 항상 확인 필요 / extra-video suffix: search the parent work, always review
  extraSuffix: [/\s+(?:비하인드|스페셜|에필로그|특별판|하드털이|메이킹|making cut|SP)$/i],
  // 제목 속 시즌 번호(유형 4) / season number inside the title
  seasonTail: [/\s+(?:시즌|season|series)\s?\d{1,2}$/i, /\s+S\d{1,2}$/, /\s+제?\s?\d{1,2}\s?기$/],
  // 이름 속 TMDB ID 태그 key — 구성 플러그인(series-mapper)이 파일·폴더 이름의 `[tmdbid-N]` 를 노드 key `tmdb:N` 으로 만든다(회차 경로에만, 영화는 아님).
  // The structure plugin turns a `[tmdbid-N]` tag in a file/folder name into the node key `tmdb:N` (episode paths only).
  tagKey: /^tmdb:(\d{1,10})$/,
};

// =====================================================================================================
// ② 문자열 도구 / String helpers
// =====================================================================================================

/**
 * @typedef {{ language: string | undefined, minConfidence: number, patterns: RegExp[], episodeTitles: boolean }} TmdbSettings
 * @typedef {{ id: number, type: 'tv' | 'movie', title: string, originalTitle: string, voteCount: number, popularity: number }} Cand
 * @typedef {{ kind: 'omit' } | { kind: 'null' } | { kind: 'link', link: MamEnrichmentLink }} Decision
 */

// 제어 문자 + 보이지 않는 서식 문자(U+200B–200F, 2028–202E, 2060–206F, FEFF) / control and invisible formatting characters
const CONTROL_RE = new RegExp(
  '[\\x00-\\x1f\\x7f-\\x9f' + [[0x200b, 0x200f], [0x2028, 0x202e], [0x2060, 0x206f], [0xfeff, 0xfeff]].map(([a, b]) => String.fromCharCode(a) + '-' + String.fromCharCode(b)).join('') + ']',
  'g',
);
const SEP_EDGE_RE = /^[\s\-–—:~·|,]+|[\s\-–—:~·|,]+$/g;
// 가나·한자·한글 음절 범위(U+3040–30FF, 3400–9FFF, AC00–D7AF) / kana, CJK ideographs, Hangul syllables
const CJK_RE = /[぀-ヿ㐀-鿿가-힯]/;

/** NFC 정규화한 문자열(문자열이 아니면 빈 문자열) / NFC string or '' */
function str(/** @type {unknown} */ v) {
  return typeof v === 'string' ? v.normalize('NFC') : '';
}

/** 제어·서식 문자 제거 + 공백 정리 / strip control chars, collapse whitespace */
function sanitize(/** @type {string} */ s) {
  return s.replace(CONTROL_RE, ' ').replace(/\s+/g, ' ').trim();
}

/** 코드포인트 단위 절단(서로게이트 쌍을 자르지 않는다) / truncate by code points */
function truncate(/** @type {string} */ s, /** @type {number} */ max) {
  const cp = Array.from(s);
  return cp.length <= max ? s : cp.slice(0, max).join('').trim();
}

/** key = NFC + 소문자 + 문자·숫자만 (한글을 지우지 않는다), 128자 상한 / lowercase letters+digits only (never strips Hangul) */
function makeKey(/** @type {string} */ title) {
  return truncate(str(title).toLowerCase().replace(/[^\p{L}\p{N}]+/gu, ''), 128);
}

/** 너무 짧은 제목: 비었거나 한 글자짜리 라틴 문자/숫자 / empty or a single non-CJK character */
function tooShort(/** @type {string} */ title) {
  const k = Array.from(makeKey(title));
  return k.length === 0 || (k.length === 1 && !CJK_RE.test(k[0]));
}

// =====================================================================================================
// ③ 설정 / Settings (`settings.get`; 비밀 `tmdbApiKey` 는 호스트가 빼므로 여기서 볼 수 없다)
// =====================================================================================================

/** @type {TmdbSettings} */
const DEFAULT_SETTINGS = { language: undefined, minConfidence: TMDB_RULES.defaultMinConfidence, patterns: [], episodeTitles: true };
/** @type {TmdbSettings} */
let settings = DEFAULT_SETTINGS;
/** @type {string | null} 마지막으로 반영한 revision (null = 아직 없음) */
let settingsRevision = null;
/** 히트만 기억하는 검색 메모(`언어|질의` → 응답). stale 응답·미스는 넣지 않는다. 설정 revision 이 바뀌면 비운다. / hit-only memo, cleared on settings change */
const memo = new Map();

/** 문자열 목록 설정: 문자열만, 공백 정리 후 비어 있지 않고 `maxChars` 이하인 것만, 최대 `maxItems` 개 / string list setting */
function cleanStrings(/** @type {unknown} */ v, /** @type {number} */ maxItems, /** @type {number} */ maxChars) {
  /** @type {string[]} */
  const out = [];
  if (!Array.isArray(v)) return out;
  for (const x of v) {
    if (out.length >= maxItems) break;
    if (typeof x !== 'string') continue;
    const t = sanitize(str(x));
    if (t !== '' && Array.from(t).length <= maxChars) out.push(t);
  }
  return out;
}

/** 사용자 정규식 한 개를 컴파일(잘못된 식은 null) / compile one user regex, null when invalid */
function compilePattern(/** @type {string} */ src) {
  for (const flags of ['iu', 'i']) {
    try {
      return new RegExp(src, flags);
    } catch (e) {
      // 다음 플래그로 / try the next flag set
    }
  }
  return null;
}

/** `settings.get` 값 → 검증된 설정. 잘못된 값은 항목별로 기본값 / validated settings, invalid values fall back per key */
function buildSettings(/** @type {Record<string, unknown>} */ vals) {
  const L = TMDB_RULES.limits;
  const lang = typeof vals.language === 'string' ? vals.language.trim() : '';
  const mc = vals.minConfidence;
  /** @type {RegExp[]} */
  const patterns = [];
  for (const src of cleanStrings(vals.excludeTitlePatterns, L.patterns, L.patternChars)) {
    const re = compilePattern(src);
    if (re) patterns.push(re);
  }
  return {
    language: TMDB_RULES.languages.includes(lang) ? lang : undefined,
    minConfidence: typeof mc === 'number' && Number.isFinite(mc) ? Math.min(1, Math.max(0, mc)) : TMDB_RULES.defaultMinConfidence,
    patterns,
    episodeTitles: typeof vals.episodeTitles === 'boolean' ? vals.episodeTitles : true,
  };
}

/**
 * `settings.get` 을 읽어 설정을 갱신한다. 어떤 오류든(구 호스트의 `unknown_method` 포함) 기본 설정으로 본다.
 * revision 이 그대로면 아무것도 다시 만들지 않는다. 호스트가 revision 을 주지 않으면(`""`) 설정 없음으로 본다.
 * Read `settings.get`; any failure means default settings. Rebuilt only when `revision` changes. The secret key never reaches the plugin.
 */
function refreshSettings() {
  /** @type {unknown} */
  let res = null;
  try {
    // 마지막으로 반영한 revision 을 넘기면 호스트가 값 전체를 복사·직렬화하지 않고 `unchanged` 만 준다
    res = mam.host.call('settings.get', settingsRevision === null ? {} : { ifRevision: settingsRevision });
  } catch (e) {
    res = null;
    // `ifRevision` 를 모르는 호스트(bad_request)는 값을 통째로 받는 형태로 한 번 더 부른다
    if (settingsRevision !== null && /** @type {MamHostError} */ (e).code === 'bad_request') {
      try {
        res = mam.host.call('settings.get', {});
      } catch (e2) {
        res = null;
      }
    }
  }
  const r = /** @type {{ values?: unknown, revision?: unknown, unchanged?: unknown } | null} */ (res && typeof res === 'object' ? res : null);
  const revision = r && typeof r.revision === 'string' ? r.revision : '';
  // `{ unchanged: true, revision }` 은 넘긴 revision 과 같을 때만 오므로 여기서 반환된다 (값 없는 다른 revision 은 설정 없음으로 본다)
  if (revision === settingsRevision) return;
  const vals = r && r.values && typeof r.values === 'object' && !Array.isArray(r.values) ? /** @type {Record<string, unknown>} */ (r.values) : {};
  settings = revision !== '' ? buildSettings(vals) : DEFAULT_SETTINGS;
  memo.clear();
  settingsRevision = revision;
}

// =====================================================================================================
// ④ TMDB 연결 판단 / TMDB link decision (노드 입력과 캐시만 사용)
// =====================================================================================================

/** 소문자 제목이 코드형·비작품이거나 사용자 제외 패턴에 맞는가 / code-like title or user exclusion pattern */
function titleExcluded(/** @type {string} */ title) {
  const t = sanitize(str(title));
  const lower = t.toLowerCase();
  return TMDB_RULES.codeTitle.some((re) => re.test(lower)) || settings.patterns.some((re) => re.test(t));
}

/**
 * 노드 제목 → 검색 질의. 편성 접두·접미와 제목 속 시즌 번호를 걷어 낸다. 부가 영상 접미가 있으면 `review` (부모 작품으로 검색, 단독 연결은 확인 필요).
 * Node title → search query; `review` is set for extra-video suffixes.
 * @returns {{ query: string, review: boolean } | null}
 */
function buildQuery(/** @type {string} */ title) {
  let s = sanitize(str(title));
  let review = false;
  for (const re of TMDB_RULES.prefix) {
    const n = s.replace(re, '').trim();
    if (n !== s && !tooShort(n)) s = n;
  }
  for (const re of TMDB_RULES.extraSuffix) {
    const n = s.replace(re, '').replace(SEP_EDGE_RE, '');
    if (n !== s && !tooShort(n)) {
      s = n;
      review = true;
    }
  }
  for (const re of [...TMDB_RULES.airSuffix, ...TMDB_RULES.seasonTail]) {
    const n = s.replace(re, '').replace(SEP_EDGE_RE, '');
    if (n !== s && !tooShort(n)) s = n;
  }
  // 호스트 질의 가드(경로 모양·드라이브 접두)에 걸리지 않게 / keep clear of the host query guard
  s = truncate(sanitize(s.replace(/[\\/]+/g, ' ').replace(/^([A-Za-z]):/, '$1 ')), TMDB_RULES.maxQueryChars);
  return tooShort(s) ? null : { query: s, review };
}

/** 비교용 정규형: NFKC + 소문자 + 문자·숫자만 / comparison form: NFKC, lowercase, letters and digits only */
function simNorm(/** @type {unknown} */ v) {
  return typeof v === 'string' ? v.normalize('NFKC').toLowerCase().replace(/[^\p{L}\p{N}]+/gu, '') : '';
}

/** 문자 bigram Dice 계수 / character-bigram Dice coefficient */
function dice(/** @type {string} */ a, /** @type {string} */ b) {
  const ca = Array.from(a);
  const cb = Array.from(b);
  if (ca.length < 2 || cb.length < 2) return 0;
  /** @type {Map<string, number>} */
  const grams = new Map();
  for (let i = 0; i < ca.length - 1; i++) {
    const g = ca[i] + ca[i + 1];
    grams.set(g, (grams.get(g) || 0) + 1);
  }
  let overlap = 0;
  for (let i = 0; i < cb.length - 1; i++) {
    const g = cb[i] + cb[i + 1];
    const n = grams.get(g) || 0;
    if (n > 0) {
      overlap++;
      grams.set(g, n - 1);
    }
  }
  return (2 * overlap) / (ca.length - 1 + cb.length - 1);
}

/** 질의가 너무 짧아 "포함"이 우연일 수 있는가(라틴 3자 이하, 한자·한글 1자) / query too short for a meaningful containment */
function tooShortToContain(/** @type {string} */ nq) {
  const cp = Array.from(nq);
  return cp.length < 2 || (cp.length < 4 && !cp.some((c) => CJK_RE.test(c)));
}

/** 질의와 후보 제목의 유사도 0..1: 같으면 1, 질의가 후보에 포함되면 0.7~0.8, 아니면 Dice / similarity of query and candidate title */
function similarity(/** @type {string} */ query, /** @type {unknown} */ candidate) {
  const nq = simNorm(query);
  const nc = simNorm(candidate);
  if (nq === '' || nc === '') return 0;
  if (nq === nc) return 1;
  const d = dice(nq, nc);
  if (nc.includes(nq) && !tooShortToContain(nq)) return Math.min(TMDB_RULES.containedMax, Math.max(d, TMDB_RULES.containedMin));
  return d;
}

/** 후보 한 건 검증(방어): `tv`·`movie` 만, 유효한 id. `person` 등은 호스트가 이미 걸러 주지만 믿지 않는다. / defensive candidate check */
function asCandidate(/** @type {unknown} */ c) {
  const o = /** @type {Record<string, unknown> | null} */ (c && typeof c === 'object' ? c : null);
  if (!o || (o.type !== 'tv' && o.type !== 'movie')) return null;
  const id = o.id;
  if (typeof id !== 'number' || !Number.isInteger(id) || id < 1 || id > TMDB_RULES.maxId) return null;
  return /** @type {Cand} */ ({
    id,
    type: o.type,
    title: typeof o.title === 'string' ? o.title : '',
    originalTitle: typeof o.originalTitle === 'string' ? o.originalTitle : '',
    voteCount: typeof o.voteCount === 'number' && Number.isFinite(o.voteCount) ? o.voteCount : 0,
    popularity: typeof o.popularity === 'number' && Number.isFinite(o.popularity) ? o.popularity : 0,
  });
}

/** 동점·동명 정렬: 투표 수 → 인기도 → id → TV 먼저. 같은 입력이면 항상 같은 순서 / deterministic tie-break */
function byVotes(/** @type {{ c: Cand }} */ a, /** @type {{ c: Cand }} */ b) {
  return b.c.voteCount - a.c.voteCount || b.c.popularity - a.c.popularity || a.c.id - b.c.id || (a.c.type === b.c.type ? 0 : a.c.type === 'tv' ? -1 : 1);
}

/**
 * `meta.search` 한 번(캐시만 읽음, **노드 범위 — `assetId` 없음**). 던지는 오류(`unavailable` 등)는 호출한 쪽이 잡는다. params 는 정확히 `{query, language?}`.
 * One `meta.search` call (cache only, node scope — NO `assetId`). Errors propagate. Params are exactly `{ query, language? }`.
 * @returns {{ language: string, results: unknown[] }}
 */
function search(/** @type {string} */ query, /** @type {string | undefined} */ language) {
  const memoKey = `${language ?? ''}|${query}`;
  const known = memo.get(memoKey);
  if (known) return known;
  const params = language === undefined ? { query } : { query, language: /** @type {MamMetaLanguage} */ (language) };
  const res = mam.host.call('meta.search', params);
  const out = { language: typeof res.language === 'string' ? res.language : language ?? '', results: Array.isArray(res.results) ? res.results : [] };
  if (res.stale !== true) {
    if (memo.size >= TMDB_RULES.memoMax) memo.delete(/** @type {string} */ (memo.keys().next().value));
    memo.set(memoKey, out);
  }
  return out;
}

/** 호스트가 던진 오류(코드 있음)인가 / a host-side error carrying a code */
function isHostError(/** @type {unknown} */ e) {
  return !!e && typeof e === 'object' && typeof (/** @type {{ code?: unknown }} */ (e).code) === 'string';
}

/**
 * 검색으로 노드를 연결한다. 미스·거절은 `omit`(판단 보류 — 호스트가 뒤에서 받은 뒤 다시 호출), 후보가 없거나 점수가 낮으면 `null`.
 * Link by search. Miss/rejection → `omit`; no candidate or low score → `null`.
 * @returns {Decision}
 */
function linkBySearch(/** @type {string} */ title) {
  const q = buildQuery(title);
  if (!q) return { kind: 'null' };
  /** @type {{ c: Cand, s: number, t: Set<string> }[]} t = `언어|정규화 제목` / `lang|normalized title` */
  let scored = [];
  /** 후보를 (종류, id) 로 합친다: 점수는 언어별 최댓값 / merge by (type,id), keeping the best score */
  const absorb = (/** @type {unknown[]} */ list, /** @type {string} */ lang) => {
    const seen = new Map(scored.map((x) => [`${x.c.type}:${x.c.id}`, x]));
    for (const raw of list) {
      const c = asCandidate(raw);
      if (!c) continue;
      const s = Math.max(similarity(q.query, c.title), similarity(q.query, c.originalTitle));
      const nt = simNorm(c.title);
      const prev = seen.get(`${c.type}:${c.id}`);
      if (prev) {
        prev.s = Math.max(prev.s, s);
        prev.c.voteCount = Math.max(prev.c.voteCount, c.voteCount);
        prev.c.popularity = Math.max(prev.c.popularity, c.popularity);
        if (nt !== '') prev.t.add(`${lang}|${nt}`);
      } else {
        const x = { c, s, t: new Set(nt !== '' ? [`${lang}|${nt}`] : []) };
        seen.set(`${c.type}:${c.id}`, x);
        scored.push(x);
      }
    }
  };
  const best = () => scored.reduce((m, x) => Math.max(m, x.s), 0);
  try {
    const first = search(q.query, settings.language);
    absorb(first.results, first.language);
    if (best() < TMDB_RULES.strongScore && first.language !== TMDB_RULES.fallbackLanguage) {
      absorb(search(q.query, TMDB_RULES.fallbackLanguage).results, TMDB_RULES.fallbackLanguage);
    }
  } catch (e) {
    if (isHostError(e)) return { kind: 'omit' };
    throw e;
  }
  if (scored.length === 0) return { kind: 'null' };

  // 동명(E7): 0.9 이상이 둘 이상이면(TV·영화 합쳐서) 투표 수 최대 + 확인 필요 / same-name: ≥2 strong candidates → most votes + review
  const strong = scored.filter((x) => x.s >= TMDB_RULES.strongScore).sort(byVotes);
  scored = scored.sort((a, b) => b.s - a.s || byVotes(a, b));
  const top = scored[0];
  // 같은 제목(1.0.1): 최고 후보와 현지화 제목이 정확히 같은 다른 후보가 있으면(원제 불일치로 점수가 낮아도) 동명 — 같은 언어 응답의 제목끼리만 비교
  // Same localized title (1.0.1): another candidate with exactly the same normalized localized title as the best → same-name, even if its own score is low.
  const sameTitle = top.s >= TMDB_RULES.strongScore ? scored.filter((x) => x !== top && [...x.t].some((k) => top.t.has(k))) : [];
  const pool = strong.length >= 2 || sameTitle.length > 0 ? [...new Set([...strong, top, ...sameTitle])].sort(byVotes) : [];
  const sameName = pool.length >= 2;
  const pick = sameName ? pool[0] : top;
  const review = q.review || sameName;
  // 점수는 동명 묶음 중 최고 후보(top)의 값 — 투표 수로 고른 후보의 점수가 낮아도 연결 자체는 top 이 통과했기 때문 / confidence comes from the best-scoring candidate
  const score = sameName ? top.s : pick.s;
  const high = score >= settings.minConfidence && score >= TMDB_RULES.floorScore;
  if (!high && score < TMDB_RULES.reviewScore) return { kind: 'null' };
  /** @type {MamEnrichmentLink} */
  const link = { source: 'tmdb', type: pick.c.type, id: pick.c.id };
  if (!high || review) link.review = true;
  return { kind: 'link', link };
}

/**
 * 1단 노드의 연결 판단 — 노드 입력(key·title)과 캐시만 쓴다(E7).
 * ① 제목 제외 → `null` ② ID 태그 key(`tmdb:N`, 구성 플러그인이 `[tmdbid-N]` 에서 만든 key) → TV 직접 ③ 검색.
 * @returns {Decision}
 */
function decideNode(/** @type {{ key: string, title: string }} */ node) {
  if (titleExcluded(node.title)) return { kind: 'null' };
  const tag = TMDB_RULES.tagKey.exec(str(node.key));
  if (tag) {
    const id = Number(tag[1]);
    if (id >= 1 && id <= TMDB_RULES.maxId) return { kind: 'link', link: { source: 'tmdb', type: 'tv', id } };
  }
  return linkBySearch(node.title);
}

/**
 * 판단을 보강 결과로 바꾼다. `omit` → `{}`(이전 연결 유지) · `null` → `{ link: null }` · `link` → `{ link }`.
 * `seasons: false` 는 설정 `episodeTitles` 가 꺼져 있거나 연결이 영화일 때(3.0.0 은 영화 연결에 시즌·회차 ref 를 붙이지 않았다 — 시즌 조회를 만들지 않는다).
 * @returns {MamEnrichmentResult}
 */
function toResult(/** @type {Decision} */ d) {
  if (d.kind === 'omit') return {};
  if (d.kind === 'null') return { link: null };
  return settings.episodeTitles && d.link.type === 'tv' ? { link: d.link } : { link: d.link, seasons: false };
}

// =====================================================================================================
// ⑤ provider 진입점 / provider entry point (호출당 호스트 호출: settings.get + meta.search 최대 2)
// =====================================================================================================

mam.providers.register('tmdb', (p) => {
  if (p.kind !== 'enrichment') return null;
  refreshSettings();
  return toResult(decideNode(p.node));
});
