# series-mapper (시리즈 정리)

파일 이름과 폴더 이름만 보고 동영상을 **시리즈 › 시즌 › 회차**(회차가 있을 때) 또는 **제목 노드**(회차가 없을 때)로 묶어, 라이브러리에 구성 보기(`series` 구성 하나)를 만드는 기본 제공 플러그인입니다. 새 설치에서는 권한(메타데이터 읽기, 위치(상대 경로) 읽기)이 허용된 채 켜진 상태로 설치되고, 이전 버전에서 올라온 설치는 켬/끔 상태가 그대로입니다.

- 원본 파일을 열지 않고 직접 네트워크를 쓰지 않습니다. 호스트가 주는 `asset.get`(파일 이름·크기·관리 폴더 기준 상대 경로)과 `asset.siblings`(같은 폴더의 파일 목록)로 트리를 만듭니다. **TMDB 는 이 플러그인이 하지 않습니다** — 별도 플러그인 `app.velio.tmdb` 가 이 구성의 1단 노드(key·제목)를 보고 연결합니다(아래 "TMDB 와의 관계"). 자산 하나당 호스트 호출은 3회(`settings.get`·`asset.get`·`asset.siblings`)입니다.
- 결과는 판단 근거별 신뢰도(`confidence`)와 함께 돌려줍니다. 0.6 미만이면 앱이 "확인 필요"로 분류하므로 사용자가 제안을 수락하거나 다른 시리즈로 옮길 수 있습니다.
- 구성 1개: `series`(트리 제목 "시리즈", 매니페스트 `shape: "series"`, 최대 2단 — 시리즈 › 시즌). **TV와 영화를 구분하지 않습니다**: 회차 패턴이 있으면 `시리즈 › (시즌)`, 없으면 제목 1단 노드(속편은 같은 노드로 묶임). 같은 제목의 TV와 영화는 한 노드(key = 제목)로 합쳐집니다. 라이브러리 그룹(사용자 정의)을 열면 연결한 관리 폴더의 자산만으로 이 트리를 거릅니다.

## 판단 순서 (요약)

1. 파일 이름·폴더 이름을 NFC로 정규화(macOS·일부 NAS의 분해형 한글도 같은 이름이 됨).
2. 구성 밖(`null`): Extras류 폴더 안, 샘플·예고편·카메라/화면 녹화 이름, 같은 폴더 최대 영상의 5% 이하이면서 200MB 미만인 영상.
3. 회차 패턴이 있으면 `시리즈 › (시즌)` 경로, 제목은 패턴 앞부분(없으면 상위 폴더, 시즌 폴더는 건너뜀). 시즌은 패턴 → 가장 가까운 시즌 폴더 → 없음 순.
4. 회차가 아니고 제목을 정할 수 있으면 제목 1단 노드. key = 연도·속편 표시를 뺀 제목, 정렬 = 속편 번호 → 연도.
   - **R1(번호 + 제목 폴더)**: 회차 패턴이 없어도 같은 폴더에 `01.제목`·`02 제목` 꼴 영상이 서로 다른 번호로 3개 이상이면 시리즈 = 폴더 이름(`최승필_책읽기의.기적` → `최승필 책읽기의 기적`), 회차 = 앞 번호, 라벨 `E01 — 제목`, 신뢰도 0.7(`numberedFolder`). 폴더 이름이 일반 폴더(`movie`·`영화`·`다운로드` 등 + 설정의 `extraGenericFolders`)·시즌 폴더이거나 형제 목록이 잘렸으면 적용하지 않고, 연도가 있는 이름(`12 Angry Men (1957)`)은 세지 않습니다. 번호 매긴 영화 모음이 일반 폴더가 아닌 폴더에 있으면 폴더 이름 시리즈로 묶이는 것이 알려진 절충입니다.
5. key = 소문자 + 문자·숫자(`\p{L}\p{N}`)만 남김. 한글을 지우지 않습니다(라틴 문자만 남기는 방식은 한글 제목을 통째로 지웁니다).

## RULES 항목 (`main.js` 맨 위 — 고치는 곳은 여기뿐)

| 항목 | 역할 | 예 |
|---|---|---|
| `episode` | 회차 패턴. 위에서부터 먼저 맞는 것 하나. 이름 있는 그룹 `season`·`eps`·`date`, `conf`는 `confidence` 키 | `Show.S01E03` · `S01E01E02`(첫 회차로 정렬, 라벨에 범위) · `S00E01`(스페셜) · `1x03` · `Season 1 Episode 3` · `시즌2 03화` · `프로그램.E123.240101`(정렬은 회차, 날짜는 라벨) · `3화`/`제3회` · `E03` · `Show - 03` · `프로그램 240102`(날짜만) · `발리에서 생긴일 01부`·`제3부`(N부 — 날짜 규칙 뒤, `20부작` 처럼 뒤가 한글이면 제외) · `프로그램.060506.e001`(날짜가 회차 앞 — 날짜는 제목에서 빼고 라벨로) · `드라마 1-2회 합본`(범위·합본은 제목에서 뺌, 첫 회차로 정렬) · `dashNumber` 는 이름에 연도가 있으면 건너뜀(`Title (2023) - 2` 는 영화) |
| `seasonFolder` | 시즌 폴더 이름. 그룹 `n`(필수), `title`(선택) | `Season 01` · `시즌 2` · `S1` · `2기` · `Breaking Bad Season 1`(제목 포함) |
| `specialFolder` | 시즌 0(스페셜) 폴더 | `Specials` · `스페셜` · `특집` |
| `specialSuffix` | 스페셜 폴더 안 파일 제목 끝에서 뺄 낱말 | `겨울 항구 스페셜 01화` → `겨울 항구` |
| `titleStrip` | 제목 끝에서 지울 꼬리: 합본·회차 범위·`최종` | `1-2회 합본` · `합본` · `1-2회` · `최종` |
| `titleDate` | 제목 끝의 방송 날짜(그룹 `date`) — 제목에서 빼고 라벨 날짜로 | `예능 060506` + `e001` |
| `titleSeason` | 제목 끝 `시즌N`/`Season N` → 시즌 노드 (방송 클립 프로그램명에도 사용) | `슈가맨 시즌2.E19` → 시리즈 `슈가맨` › 시즌 2 |
| `trailTag` | `제목 01 <꼬리>` 형태에서 번호 뒤에 와도 되는 낱말 | `자체자막` · `완결` · `final` |
| `clipTail` · `clipProgramSep` | 방송 클립 이름 `[클립 제목] … [프로그램명 시즌4_English] _ KBS 220814 방송` — 끝의 `_ 채널 날짜 방송` 이 맞으면 마지막 `[...]` 의 `_` 앞이 시리즈, 클립 제목은 라벨, 날짜가 정렬. 채널 목록(KBS·MBC·SBS·JTBC·tvN·EBS·…)은 `clipTail` 안 | 신뢰도 `clip 0.8` |
| `noise` | 제목에서 뺄 잡음 낱말(대소문자 무시, 첫 낱말 제외). 영화는 첫 잡음부터 뒤를 버림 | `WEB-DL` · `BluRay` · `NEXT` · `한글자막` |
| `noisePattern` | 정규식 잡음(`g` 필수): 해상도·코덱(`-릴리스그룹` 포함)·오디오·비트 | `1080p` · `1920x1080` · `H.264-GRP` · `DDP5.1` · `5.1`·`2.0`·`7.1`·`6CH`(오디오 채널 — 회차로 읽히지 않게) |
| `idTag` | 이름 속 ID → TV key 가 `tmdb:123`·`imdb:tt…`·`tvdb:…`. 영화에는 쓰지 않음(ID 가 작품마다 달라 속편이 묶이지 않음) | `Show (2019) [tmdbid-99001]` · `{imdb-tt1234567}` |
| `extraFolder` | 이 이름의 폴더(경로 어느 단계든) 아래는 구성 밖 | `Extras` · `Featurettes` · `Trailers` · `부가영상` · `예고편` |
| `genericFolder` | 제목으로 쓰지 않을 일반 폴더 | `TV` · `Movies` · `드라마` · `다운로드` |
| `sample` | 샘플 크기 규칙: 최대 영상의 `maxShare` 이하이고 `maxBytes` 미만 | 8GB 옆 150MB 영상 → 구성 밖 (작은 회차가 큰 파일 옆에 있으면 같이 걸릴 수 있음) |
| `exclude` | 파일 이름이 맞으면 구성 밖 | `sample` · `trailer` · `예고편` · `VID_2024…` · `IMG_1234` · `녹화_…` |
| `genericName` | 영화 파일 이름이 일반 이름이면 폴더 이름을 제목으로 | `movie.mkv` · `CD1.mkv` · `본편.mkv` |
| `notMovie` | 연도 없는 숫자뿐인 이름은 영화가 아님(연도 꼴 `1917`·`2012`는 제외) | `1234567.mp4` |
| `sequel` | 영화 속편 표시(끝에서 제거) | `Starfall 2` · `Starfall II` · `Starfall Part 2` · `별빛 전쟁 4편` · `별빛전쟁3` · `Starfall 2 - Rising`(부제가 붙은 속편 — 번호 뒤를 뗌) |
| `aliases` | 표기 변형(정규화 key 비교) → 표시 제목. 시리즈 제목과 영화 제목에 적용 | `"breaking bad": "브레이킹 배드"` · `"aliens": "에이리언 2"` |
| `confidence` | 판단 근거별 신뢰도. 최종값 = 회차 근거와 제목 근거 중 낮은 쪽 | `pattern 0.9` · `folderTitle 0.8` · `bareNumber 0.5`(→ 확인 필요) · `byOrder 0.4`(→ 확인 필요) · `clip 0.8` · `prefixFolder 0.7` · `prefixSiblings 0.5`(→ 확인 필요) · `numberedFolder 0.7` |
| `text` | 시즌 노드 표시 이름 | `시즌 {n}` · `스페셜` |
| `limits` | 형제 검사 상한(호출당 CPU)·다회차 범위·연도 허용 범위 | `maxSiblingsScanned 200` |

### 형제(같은 폴더) 맥락

- **영화 모음 폴더**(R1 에 해당하지 않을 때): 회차 패턴이 있는 형제가 없고 제목 key 가 2개 이상 다르면 모음 폴더로 보고 폴더 이름을 제목으로 쓰지 않습니다.
- **제목 + 번호 이름**(`드라마 01.mp4`, `드라마 16 자체자막.mp4`): 같은 접두의 번호 형제가 3개 이상이고 접두가 폴더 이름과 같으면 회차(`prefixFolder 0.7`). 폴더 이름이 다르면 0 채운(`01`)·10 이상 번호일 때만 확인 필요(`prefixSiblings 0.5`). 연도가 있는 이름(`Title 2 (2002)`)과 형제 2개 이하는 영화로 둡니다.
- **영화 분할 파일**(`splitPart`): `CD1`·`Disc 2`·`DVD1`·`_1`/`_2` 는 제목·속편 판정 전에 지워 같은 영화(같은 key·같은 정렬)가 됩니다. `Part 2` 는 속편 표시라 지우지 않습니다.
- **번호만 있는 파일**(`03.mkv`, `01 - 제목.mkv`): 시즌 폴더 안이거나 같은 폴더에 그런 영상이 2개 이상일 때만 회차로 봅니다. 신뢰도 0.5 → 확인 필요.
- **번호가 전혀 없는 회차**: 시즌 폴더 안에 번호 없는 영상만 2개 이상 있을 때(목록이 잘리지 않았을 때) 자연 정렬 이름 순서로 회차를 배정합니다. 신뢰도 0.4 → 확인 필요. 이름 순서는 방영 순서와 다를 수 있으므로 반드시 확인하세요.
- 형제 목록을 못 받으면(권한·범위 오류) 형제 없이 계속합니다.

## 구조 속성 `attrs` 와 TMDB 와의 관계 (4.0.0~)

> This application uses TMDB and the TMDB APIs but is not endorsed, certified, or otherwise approved by TMDB.
> 이 앱은 TMDB 와 TMDB API 를 사용하지만 TMDB 가 보증·인증·승인한 것이 아닙니다.

3.0.0 이 흡수했던 TMDB 연결은 4.0.0 에서 **별도 동봉 플러그인 `app.velio.tmdb`**(보강 provider)로 분리됐습니다. 이 플러그인은 트리만 만들고 TMDB 와 관련된 권한(`meta.tmdb`)·비밀(`tmdbApiKey`)·설정 키가 없습니다. 이전 `ref` 는 더 이상 내지 않습니다(출력은 3.0.0 의 TMDB 권한 없는 출력과 같고, 아래 `attrs` 만 더해집니다).

- **`attrs`(권한 불필요, 무조건 출력)**: 이름에서 시즌 번호를 뽑았을 때만 — 시즌 노드 `path[1].attrs = { season }`, 자산 `attrs = { season, episode? }`. 시즌 0..=1000, 회차 0..=10000, 범위 밖이거나 시즌이 없으면(`E03` 만 있는 이름 등) `attrs` 를 내지 않습니다. 동의·`meta.status`·옛 `episodeTitles` 설정과 무관한 **구조 데이터**입니다(영화로 연결돼도 같습니다 — 시즌 조회 여부는 보강 플러그인이 정합니다).
- **노드 key·제목·`sort`·`label`·`confidence` 는 3.0.0 과 같습니다.** 사용자 DB 의 연결·수정이 노드 key 로 이어지므로 코퍼스 스냅샷(`test/baseline-3.0.0/`, 3.0.0 의 TMDB 권한 없는 출력)과 `attrs` 를 뺀 출력이 같은지를 테스트(T-sm-08)가 지킵니다.
- **TMDB 연결은 `app.velio.tmdb` 가 합니다.** 매니페스트가 `shape: "series"` 를 선언한 구성의 1단 노드(key·제목·attrs)를 입력으로 받아 연결합니다. 동의·API 키·언어·제외 패턴·`minConfidence`·`episodeTitles` 설정, 보내는 것/보내지 않는 것, 알려진 한계는 그 플러그인의 README 를 보세요. 이름 속 `[tmdbid-1399]` 태그는 이 플러그인이 노드 key `tmdb:1399` 로 만들어 주고(`idTag`), 보강 플러그인이 key 에서 읽어 TV 1399 로 직접 연결합니다.
- 이전의 `excludeFolders`(폴더 단위 TMDB 제외)는 노드 단위 보강으로 바뀌며 사라졌습니다. 개인 영상은 라이브러리 그룹에 넣지 않거나 `app.velio.tmdb` 의 `excludeTitlePatterns` 로 제외하세요.

## 설정 파일 (`settings.json`, 1.0.2~)

코드를 고치지 않고 **데이터 값**(파서용 3개 — 4.0.0~ TMDB 용 키는 `app.velio.tmdb` 의 설정 파일로 옮겨졌습니다)만 바꾸는 방법입니다. 설정 > 플러그인 > `series-mapper` 카드의 **[설정 열기]** 로 사용자 파일(`MAMData\plugin-data\app.velio.series-mapper\settings.json`)이 만들어지고 열립니다. 주석(`//`, `/* */`)과 끝 쉼표를 쓸 수 있습니다.

| 키 | 형식 | 역할 |
|---|---|---|
| `aliases` | 객체 `{ "표기 변형": "표시 제목" }` | 제목 통합 표에 더합니다. 같은 변형이면 이 값이 기본 표(`RULES.aliases`)보다 우선 |
| `extraNoise` | 문자열 배열 | 추가 잡음 낱말(대소문자 무시, 공백 없는 낱말, 파일 이름 첫 낱말 제외) |
| `extraGenericFolders` | 문자열 배열 | 제목으로 쓰지 않을 폴더 이름(정확히 같은 이름, 대소문자 무시) |

- 한도: `aliases` 1,000개(변형·표시 제목 각 200자 이하), 배열 200개(각 64자 이하). 넘거나 형식이 맞지 않는 항목은 무시됩니다(형식이 다른 키 전체는 기본값 사용).
- **저장해도 이미 처리한 영상에는 자동 반영되지 않습니다.** 설정에서 범위 내 전체 실행을 다시 해야 합니다. 앞에서 사용자가 직접 옮기거나 합친 결과는 유지됩니다.
- 판정 신뢰도(`minConfidence`)·회차 정규식·표시 문자열은 설정으로 바꿀 수 없습니다(그 부분은 아래 "수정해서 쓰기").
- 호스트가 설정을 주지 못하는 환경(구 버전 앱 등)에서는 빈 설정(기본 동작)으로 동작합니다. 판단은 `revision` 이 바뀔 때만 표를 다시 만듭니다.
- 이 파일은 DB 백업에 포함되지 않습니다. 필요하면 따로 보관하세요.
- **1.0.4**: 구성 선언 `excludeClassifiedBy`(영화↔TV 가 서로 분류한 자산을 상대의 "분류되지 않음"에서 뺌)가 들어가고, `movies` 의 `minMembers` 가 2 → 1 이 되어 1편뿐인 영화도 영화 트리에 편 1개짜리 노드로 나타납니다("분류되지 않음"에 쌓이지 않음). 트리 제목은 "TV 시리즈"·"영화 시리즈" → "TV"·"영화" 로 바뀌었습니다(내부 id 는 그대로). 설정 파일은 1.0.2~ 입니다. 동봉 자동 업그레이드는 **버전이 오를 때만** 다시 설치하므로 1.0.4 로 올라가면 새 선언이 반영되고, 패키지 변경(`main.js`·템플릿)을 감지해 **모든 영상이 한 번 다시 처리**됩니다(백그라운드, 결과는 기본 설정에서 이전과 같음). 1.0.1 에서 올라오는 경우에도 재처리는 한 번입니다. 자산당 호스트 호출은 3회(`settings.get` 포함)입니다.

- **2.0.0**: 구성 `tv`·`movies` 를 `series` 하나로 합치고(`excludeClassifiedBy` 제거 — 호스트 기능은 유지), 규칙 R1 을 넣었습니다. 구성 id 가 바뀌므로 이전 `tv`·`movies` 분류·사용자 수정(옮기기·합치기·이름 변경)은 이어지지 않고, 업그레이드 시 호스트가 사라진 구성의 데이터를 지운 뒤 모든 영상이 `series` 로 한 번 다시 처리됩니다(백그라운드). 권한 변화는 없습니다.
- **2.0.1**: 한국어 `N부`·`제N부` 회차 표기(`발리에서_생긴일_01부`)를 인식합니다. 날짜가 있는 방송(`가요대축제.231215.1부`)은 지금처럼 날짜로 정렬하고, `20부작` 같은 낱말은 회차로 읽지 않습니다. 두 편짜리 영화 `외계+인 1부`·`2부` 는 시리즈 하나(E01·E02)로 묶입니다. 버전이 오르므로 동봉 자동 업그레이드 뒤 기존 영상이 한 번 다시 판정됩니다(백그라운드).

- **3.0.0**: TMDB 연결(별도 플러그인 tmdb-mapper)을 흡수합니다. 파서는 2.0.1 과 같고(트리 key 도 같음), 권한 `meta.tmdb`·비밀 `tmdbApiKey`·설정 6개 키(`tmdbApiKey`·`language`·`minConfidence`·`excludeTitlePatterns`·`excludeFolders`·`episodeTitles`)가 추가됩니다. 트리 제목은 "시리즈" 그대로입니다. TMDB 동의 전에는 2.0.1 과 같은 출력이며 호스트 호출만 `meta.status` 1회 늘어납니다. 패키지 해시가 바뀌므로 업그레이드 뒤 기존 영상이 한 번 다시 처리됩니다(백그라운드).
- **4.0.0** (앱 0.2.0, `engines.mam >=0.2.0`): 구성 전용으로 되돌리고 TMDB 를 별도 동봉 플러그인 `app.velio.tmdb` 1.0.0 으로 분리합니다. 매니페스트: 구성 `series` 에 `shape: "series"` 추가, 권한 `meta.tmdb`·비밀 `tmdbApiKey` 제거, 설정 템플릿은 `aliases`·`extraNoise`·`extraGenericFolders` 3개만(TMDB 키 6개는 새 플러그인으로 이관, `excludeFolders` 는 폐기). 출력: `ref` 대신 권한 불필요한 `attrs`(시즌 노드 `{ season }`, 자산 `{ season, episode? }`)를 항상 냅니다. 노드 `key`·`title`·`sort`·`label`·`confidence` 는 3.0.0 과 같아(코퍼스 8종 전수 검증) 사용자 연결·수정이 이어집니다. 자산당 호스트 호출 3회(`meta.status` 제거). 패키지 해시가 바뀌므로 업그레이드 뒤 기존 영상이 한 번 다시 처리됩니다(백그라운드).

## 수정해서 쓰기

1. 설정 > 플러그인에서 `series-mapper` 카드의 `⋯` > **편집용 복사본 만들기…** 로 원하는 폴더에 소스를 복사합니다(관리 폴더·MAMData 안은 거부됩니다).
2. 복사본의 `main.js` 맨 위 `RULES` 만 고칩니다. 예: `aliases` 에 `"표기 변형": "표시 제목"` 추가, `noise` 에 릴리스 그룹 이름 추가.
3. **폴더에서 설치** 로 같은 id(`app.velio.series-mapper`)를 설치하면 출처가 "사용자 설치"로 바뀝니다. 이후 앱 업데이트가 이 플러그인을 자동으로 바꾸지 않습니다(사용자 수정 유지). 기본 제공본으로 되돌리려면 "기본 제공본으로 되돌리기"(다시 설치)를 씁니다.
4. `plugin.json` 의 id 를 바꿔 설치하면 별도 플러그인으로 동작하고 별도 트리가 생깁니다.
5. 타입 점검: 복사본 폴더에서 `tsc --ignoreConfig --noEmit --allowJs --checkJs main.js` (같은 폴더의 `plugin-api.d.ts` 를 참조).

규칙을 고친 뒤에는 설정에서 범위 내 전체 실행을 해야 기존 파일에도 반영됩니다. 앞에서 사용자가 직접 옮기거나 합친 결과는 유지됩니다.

## 한계

- 트리는 오프라인 휴리스틱입니다. TMDB 텍스트는 노드 key·제목에 쓰이지 않고(연결은 별도 플러그인), NFO 파일은 읽지 않습니다. 파일 이름과 폴더 이름이 틀리면 결과도 틀립니다.
- 영화 시리즈는 **같은 제목 + 속편 표시**일 때만 한 노드로 묶입니다(최소 2편). 1편뿐인 영화는 1.0.4~ 제목 노드 하나로 영화 트리에 그대로 나타납니다. 제목이 다른 속편(`Aliens`)은 `aliases` 로 맞춰야 합니다. 같은 영화의 중복 릴리스·분할 파일(`CD1`·`Disc 2`·`_1`)은 같은 key·같은 정렬 값이라 시리즈(2개 이상)로 보이지 않습니다. 연도 없는 파일과 연도 있는 파일은 정렬 값이 달라 같은 영화여도 따로 셉니다.
- 스페셜 폴더 안 파일 이름의 제목 끝 `스페셜`(`겨울 항구 스페셜 01화`)은 `specialSuffix` 로 제목에서 뺍니다. 폴더 밖의 스페셜은 여전히 다른 시리즈가 될 수 있습니다.
- 같은 key 에 제목 표기가 다르면 마지막으로 처리된 표기가 노드 이름이 됩니다(별칭 표로 통일).
- 정확도는 합성 코퍼스(`test/corpus/`) 기준입니다. 개발용 측정: `node scripts/series-mapper-accuracy.mjs` (V8 기준 빠른 확인 — 권위 있는 실행은 실제 QuickJS 워커를 쓰는 Rust 시험).

---

## English summary

**4.0.0 (app 0.2.0, `engines.mam >=0.2.0`) is structure-only again**: the TMDB linking that 3.0.0 absorbed from tmdb-mapper moved to the separate bundled plugin `app.velio.tmdb` (an enrichment provider that reads depth-1 nodes: key, title, attrs). This plugin no longer declares `meta.tmdb` or the `tmdbApiKey` secret, never emits `ref`, and instead always emits permission-free structural `attrs` (`path[1].attrs = { season }`, asset `attrs = { season, episode? }`) when a season number was parsed. Node key/title/sort/label/confidence are unchanged from 3.0.0, so user links and edits (keyed by node key) carry over. The provider declares `shape: "series"`. This application uses TMDB and the TMDB APIs but is not endorsed, certified, or otherwise approved by TMDB.

`series-mapper` is a bundled plugin (installed enabled on new installs; existing installs keep their on/off state) that groups videos into **TV series › season › episode** or a one-level **title node** (no episode) in ONE structure provider, `series` — TV and movies are not distinguished — using file and folder names only. No network, never opens the file; it uses only `asset.get` (name, size, managed-folder-relative path) and `asset.siblings` (same-folder files), 2 host calls per asset.

- **Customize**: Settings > Plugins > `⋯` > *Create editable copy…*, edit the `RULES` block at the top of `main.js`, then *Install from folder* with the same id. The plugin becomes "user-installed" and stops auto-updating. Change the id in `plugin.json` to run it as a separate plugin with its own trees.
- **RULES**: `episode` (patterns such as `S01E03`, `1x03`, `E123.240101`, `3화`), `seasonFolder`/`specialFolder`, `noise`/`noisePattern`, `idTag` (`[tmdbid-123]` → key `tmdb:123`, TV only), `extraFolder`, `genericFolder`, `sample` (≤ 5% of the largest sibling and < 200 MB → outside), `exclude`, `genericName`, `notMovie`, `sequel`, `aliases`, `confidence`, `text`, `limits`.
- **Confidence** below 0.6 lands in "needs review": bare numbers (0.5) and name-ordered episodes (0.4).
- **R1 (2.0.0)**: without an episode pattern, ≥3 `01.Title`/`02 Title` videos with distinct numbers in one folder become episodes of a series named after the folder (confidence 0.7). Not applied in generic folders (`movie`, `영화`, `Downloads`, plus `extraGenericFolders`), season folders, or when the sibling list is truncated; names with a year are not counted. Same-title TV and movie share one node (key = title).
- **2.0.0**: `tv` + `movies` merged into `series`; `excludeClassifiedBy` dropped (host support stays). The provider id change discards old `tv`/`movies` classifications and user edits; the host removes the vanished providers' derived data on upgrade and every video is re-processed once.
- **2.0.1**: Korean `N부` / `제N부` episode notation (`Title_01부`) is recognised after the date rule, so date-first broadcasts (`show.231215.1부`) still sort by date; words like `20부작` (followed by Hangul) are not read as episodes. Two-part films (`외계+인 1부`/`2부`) now merge into one series. Existing videos are re-judged once after the bundled auto-upgrade.
- **Limits**: heuristics only; a title node groups ≥ 2 members with the same title plus a sequel marker (use `aliases` for differently titled sequels), while a lone film is shown as its own one-file node; accuracy figures come from the synthetic corpus in `test/corpus/`.
- **Settings (1.0.2)**: *Open settings* on the plugin card creates `MAMData\plugin-data\app.velio.series-mapper\settings.json` (comments allowed) with three data keys: `aliases` (`{ "variant": "display title" }`, wins over the built-in table), `extraNoise` and `extraGenericFolders` (string arrays). Limits: 1,000 aliases (200 chars each), 200 items per list (64 chars each); excess/invalid items are ignored. Saving does not re-process videos already handled — run "all in scope" again. The file is not in the database backup. 3 host calls per asset (incl. `settings.get`).
- **1.0.4**: adds the structure declaration `excludeClassifiedBy` (movies and TV hide assets the other tree already classified from their "Unclassified" node) and lowers `movies` `minMembers` from 2 to 1, so a lone film appears as its own node in the Movies tree instead of piling up in "Unclassified". Tree titles are now "TV" and "Movies" (ids unchanged). The bundled auto-upgrade reinstalls only when the version increases, so 1.0.4 is what delivers these declarations; the upgrade re-processes every video once (background), also when coming from 1.0.1.
- **1.0.1**: handles compilation tags (`1-2회 합본`), a date before the episode token, `Title 01` files whose prefix equals the folder name (≥3 numbered siblings), YouTube-style broadcast clips (`[clip] … [Program 시즌4_English] _ KBS 220814 방송`), audio channel tokens (`5.1 - 2.0`), and collapses duplicate releases / split files (`CD1`, `_1`) of one film into the same key and sort value.
