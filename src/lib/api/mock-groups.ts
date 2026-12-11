import type { CommandError } from "@/lib/ipc-contract"
import { LIBRARY_GROUP_FOLDERS_MAX, LIBRARY_GROUP_NAME_MAX, type LibraryGroup, type LibraryGroupsApi } from "@/lib/ipc-contract-groups"
import type { MockCtx } from "./mock-ctx"
import type { MockDb } from "./mock-data"

/** 라이브러리 그룹 mock — 메모리에만 있다. 이름 규칙·오류 코드는 백엔드(`library_groups`)와 같다. 기본은 그룹 없음. */

const err = (code: CommandError["code"], message: string): CommandError => ({ code, message })

interface GroupRec {
  groupId: number
  name: string
  nameKey: string
  sortOrder: number
  folderIds: number[]
}

interface GroupState {
  groups: GroupRec[]
  nextId: number
}

const states = new WeakMap<MockDb, GroupState>()

function stateOf(db: MockDb): GroupState {
  let s = states.get(db)
  if (!s) {
    s = { groups: [], nextId: 1 }
    states.set(db, s)
  }
  return s
}

/** NFC 로 정규화한 이름 키(소문자) — 대소문자·정규화 형태만 다른 이름은 같은 이름이다 */
const nameKeyOf = (name: string) => name.normalize("NFC").toLowerCase()

/** trim + NFC. 빈 이름·64자 초과·제어 문자는 `invalid_input("name")` */
function cleanName(raw: string): string {
  const name = raw.trim().normalize("NFC")
  if (name === "" || [...name].length > LIBRARY_GROUP_NAME_MAX || /[\u0000-\u001f\u007f]/.test(name)) throw err("invalid_input", "name")
  return name
}

/** 정렬·중복 제거 후 검증 — 없는 폴더·1 미만·500개 초과는 `invalid_input("folderIds")` */
function cleanFolderIds(db: MockDb, ids: number[]): number[] {
  const unique = [...new Set(ids)].sort((a, b) => a - b)
  if (unique.length > LIBRARY_GROUP_FOLDERS_MAX || unique.some((id) => !Number.isInteger(id) || id < 1 || !db.folders.some((f) => f.folderId === id))) {
    throw err("invalid_input", "folderIds")
  }
  return unique
}

const bySort = (a: GroupRec, b: GroupRec) => a.sortOrder - b.sortOrder || a.groupId - b.groupId

function findGroup(db: MockDb, groupId: number): GroupRec {
  const g = stateOf(db).groups.find((x) => x.groupId === groupId)
  if (!g) throw err("not_found", "group not found")
  return g
}

/**
 * 그룹 소속 판정에 쓰는 관리 폴더 id 집합 — 숨김 폴더는 연결은 유지하되 소속에서 제외한다.
 * 없는 그룹 `not_found`, `groupId < 1` `invalid_input("groupId")` (`struct_*`·`search_assets` 와 같다).
 */
export function groupFolderSet(db: MockDb, groupId: number): Set<number> {
  if (!Number.isInteger(groupId) || groupId < 1) throw err("invalid_input", "groupId")
  const hidden = new Set(db.folders.filter((f) => f.hidden === true).map((f) => f.folderId))
  return new Set(findGroup(db, groupId).folderIds.filter((id) => !hidden.has(id)))
}

function view(db: MockDb, g: GroupRec): LibraryGroup {
  const scope = groupFolderSet(db, g.groupId)
  // 그룹 갤러리 기본 필터 total 과 같은 정의 — 활성 자산 중 파일 없음 제외(오프라인은 포함), 숨김 폴더 제외
  const assetCount = db.recs.reduce((n, r) => n + (r.status === "active" && r.avail !== "missing" && scope.has(r.folderId) ? 1 : 0), 0)
  return { groupId: g.groupId, name: g.name, sortOrder: g.sortOrder, folderIds: [...g.folderIds], assetCount }
}

export function createMockGroups({ db, wait }: MockCtx): LibraryGroupsApi {
  const taken = (d: MockDb, key: string, exceptId: number | null) => stateOf(d).groups.some((g) => g.nameKey === key && g.groupId !== exceptId)
  return {
    libraryGroupsList: async () => {
      await wait()
      const d = db()
      return [...stateOf(d).groups].sort(bySort).map((g) => view(d, g))
    },
    libraryGroupCreate: async (name, folderIds) => {
      await wait()
      const d = db()
      const clean = cleanName(name)
      if (taken(d, nameKeyOf(clean), null)) throw err("already_registered", "group name")
      const ids = cleanFolderIds(d, folderIds)
      const st = stateOf(d)
      const sortOrder = st.groups.reduce((m, g) => Math.max(m, g.sortOrder), -1) + 1
      const g: GroupRec = { groupId: st.nextId++, name: clean, nameKey: nameKeyOf(clean), sortOrder, folderIds: ids }
      st.groups.push(g)
      d.version++
      return view(d, g)
    },
    libraryGroupUpdate: async (groupId, patch) => {
      await wait()
      const d = db()
      const g = findGroup(d, groupId)
      const name = patch.name === undefined ? undefined : cleanName(patch.name)
      if (name !== undefined && taken(d, nameKeyOf(name), groupId)) throw err("already_registered", "group name")
      const ids = patch.folderIds === undefined ? undefined : cleanFolderIds(d, patch.folderIds)
      if (name !== undefined) {
        g.name = name
        g.nameKey = nameKeyOf(name)
      }
      if (ids !== undefined) g.folderIds = ids
      d.version++
      return view(d, g)
    },
    libraryGroupDelete: async (groupId) => {
      await wait()
      const d = db()
      findGroup(d, groupId)
      const st = stateOf(d)
      st.groups = st.groups.filter((g) => g.groupId !== groupId)
      d.version++
    },
    libraryGroupReorder: async (groupIds) => {
      await wait()
      const d = db()
      const st = stateOf(d)
      const current = st.groups.map((g) => g.groupId).sort((a, b) => a - b)
      const given = [...groupIds].sort((a, b) => a - b)
      if (given.length !== current.length || given.some((id, i) => id !== current[i])) throw err("invalid_input", "groupIds")
      for (const [i, id] of groupIds.entries()) findGroup(d, id).sortOrder = i
    },
  }
}
