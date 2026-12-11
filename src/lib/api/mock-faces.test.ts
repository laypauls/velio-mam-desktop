// Categories: Happy (T-ui-faces-api-01 paging) / Validation (T-ui-faces-api-02 limits and errors) / Business rule (T-ui-faces-api-03 merge, reject, delete-all semantics)
import { describe, expect, it } from "vitest"
import { MAX_FACE_IDS_PER_CALL } from "@/lib/ipc-contract-faces"
import { normalizeLayout } from "@/hooks/useLayoutPersistence"
import { rejection } from "@/test/ai-helpers"
import { facesApi, SEEDED } from "@/test/faces"

describe("mock faces api", () => {
  it("T-ui-faces-api-thr [Validation] group threshold defaults to 0.55, accepts the 0.40/0.70 bounds, rounds to 0.01, and rejects out-of-range or NaN with invalid_input", async () => {
    // Arrange
    const api = facesApi()
    // Act + Assert
    expect((await api.facesGetStatus()).groupThreshold).toBe(0.55)
    expect((await api.facesSetGroupThreshold(0.4)).groupThreshold).toBe(0.4)
    expect((await api.facesSetGroupThreshold(0.7)).groupThreshold).toBe(0.7)
    expect((await api.facesSetGroupThreshold(0.614)).groupThreshold).toBe(0.61)
    for (const bad of [0.39, 0.71, Number.NaN]) {
      expect(await rejection(api.facesSetGroupThreshold(bad))).toMatchObject({ code: "invalid_input" })
    }
    expect((await api.facesGetStatus()).groupThreshold).toBe(0.61)
  })

  it("T-ui-faces-api-01 [Happy] persons are ordered by asset count with a keyset cursor; unassigned count only on the first page; faces page by faceId", async () => {
    // Arrange
    const api = facesApi({ enabled: true, noticeAccepted: true, persons: [{ name: "a", faces: 3, assetIds: [1, 2, 3] }, { name: "b", faces: 2, assetIds: [4, 5] }, { name: "c", faces: 1 }], unassigned: 5 })
    // Act
    const first = await api.personsList(null, null, 2)
    const second = await api.personsList(null, first.nextCursor, 2)
    const faces = await api.personFaces(1, null, 2)
    const rest = await api.personFaces(1, faces.nextAfter, 2)
    // Assert
    expect(first.items.map((p) => p.name)).toEqual(["a", "b"])
    expect(first.unassignedFaces).toBe(5)
    expect(second.items.map((p) => p.name)).toEqual(["c"])
    expect(second.nextCursor).toBeNull()
    expect(second.unassignedFaces).toBeNull()
    expect(faces.items.map((f) => f.faceId)).toEqual([1, 2])
    expect(rest.items.map((f) => f.faceId)).toEqual([3])
    expect(rest.nextAfter).toBeNull()
  })

  it("T-ui-faces-api-02 [Validation] enabling without the notice, unknown ids, empty/oversized id lists, merging into itself and over-long names are rejected like the server", async () => {
    // Arrange
    const api = facesApi(SEEDED)
    const off = facesApi()
    // Act + Assert
    expect((await rejection(off.facesSetEnabled(true))).code).toBe("invalid_input")
    expect((await rejection(api.personRename(99, "x"))).code).toBe("not_found")
    expect((await rejection(api.personRename(1, "가".repeat(101)))).code).toBe("invalid_input")
    expect((await rejection(api.personRename(1, "a\u0007b"))).code).toBe("invalid_input")
    expect((await rejection(api.facesSplit([]))).code).toBe("invalid_input")
    expect((await rejection(api.facesSplit(Array.from({ length: MAX_FACE_IDS_PER_CALL + 1 }, (_, i) => i + 1)))).code).toBe("invalid_input")
    expect((await rejection(api.facesMove([1], 99))).code).toBe("not_found")
    expect((await rejection(api.personsMerge(1, [1]))).code).toBe("invalid_input")
    expect((await rejection(api.personFaces(99))).code).toBe("not_found")
  })

  it("T-ui-faces-api-03 [Business rule] merge inherits a missing name, reject returns faces to unassigned, delete-all clears everything and turns the feature off", async () => {
    // Arrange
    const api = facesApi({ enabled: true, noticeAccepted: true, persons: [{ name: null, faces: 1, assetIds: [1] }, { name: "홍길동", faces: 2, assetIds: [2, 3] }] })
    // Act 1: 이름 없는 인물 1 이 이름 있는 인물 2 를 흡수
    const merged = await api.personsMerge(1, [2])
    // Assert 1
    expect(merged).toEqual({ personId: 1, faces: 2 })
    expect((await api.personsList()).items).toMatchObject([{ personId: 1, name: "홍길동", faceCount: 3 }])
    // Act 2
    const rejected = await api.faceReject([1], 1)
    // Assert 2
    expect(rejected.faces).toBe(1)
    expect((await api.assetFaces(1))[0].personId).toBeNull()
    // Act 3
    const deleted = await api.facesDeleteAll()
    // Assert 3
    expect(deleted).toEqual({ faces: 3, persons: 1 })
    expect((await api.facesGetStatus()).enabled).toBe(false)
    expect((await api.personsList()).items).toEqual([])
  })

  it("T-ui-faces-api-del [Business rule] personDelete removes only the person, releases its faces to unassigned(auto), counts assets, and a second call is not_found", async () => {
    // Arrange
    const api = facesApi(SEEDED)
    // Act
    const result = await api.personDelete(1)
    // Assert
    expect(result).toEqual({ releasedFaces: 4, changedAssets: 4 })
    expect((await api.personsList()).items.map((p) => p.personId)).toEqual([2, 3])
    expect((await api.personsList()).unassignedFaces).toBe(7)
    expect((await api.assetFaces(1))[0]).toMatchObject({ personId: null, assign: "auto" })
    expect((await rejection(api.personDelete(1))).code).toBe("not_found")
  })

  it("T-ui-faces-api-04[Boundary] a saved layout with the people section is kept; an unknown section falls back to the library", () => {
    expect(normalizeLayout({ sidebarSection: "people" }).sidebarSection).toBe("people")
    expect(normalizeLayout({ sidebarSection: "persons" }).sidebarSection).toBe("library")
  })
})

describe("mock faces api personsGet", () => {
  it("T-ui-faces-api-05 [Validation] unknown and non-positive ids are omitted, duplicates collapse, order is by id, empty is [], over 100 ids is invalid_input", async () => {
    // Arrange
    const api = facesApi(SEEDED)
    // Act + Assert
    expect(await api.personsGet([3, 1, 1, 0, -2, 99])).toEqual([
      { personId: 1, name: "홍길동" },
      { personId: 3, name: null },
    ])
    expect(await api.personsGet([])).toEqual([])
    expect((await rejection(api.personsGet(Array.from({ length: 101 }, (_, i) => i + 1)))).code).toBe("invalid_input")
  })
})
