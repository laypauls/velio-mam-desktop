// Categories: Happy (T-ui-moment-07c marks) / Boundary (T-ui-moment-07d overlap, out-of-range, empty)
import { render } from "@testing-library/react"
import { describe, expect, it } from "vitest"
import { HighlightedText, normalizeRanges } from "./HighlightedText"

describe("HighlightedText", () => {
  it("T-ui-moment-07c [Happy] splits the text into plain text and <mark> pieces without changing the content", () => {
    // Arrange + Act
    const { container } = render(<p><HighlightedText text="내년도 예산 삭감" highlights={[[4, 6], [7, 9]]} /></p>)
    // Assert
    expect(container.textContent).toBe("내년도 예산 삭감")
    expect(Array.from(container.querySelectorAll("mark")).map((m) => m.textContent)).toEqual(["예산", "삭감"])
  })

  it("T-ui-moment-07d [Boundary] overlapping, unordered and out-of-range ranges are merged/clamped; no highlights renders plain text", () => {
    expect(normalizeRanges(10, [[5, 8], [0, 3], [2, 4]])).toEqual([[0, 4], [5, 8]])
    expect(normalizeRanges(5, [[3, 99], [-4, 1], [4, 4]])).toEqual([[0, 1], [3, 5]])
    expect(normalizeRanges(5, [[3, 3]])).toEqual([])
    const { container } = render(<p><HighlightedText text="abc" highlights={[]} /></p>)
    expect(container.querySelector("mark")).toBeNull()
    expect(container.textContent).toBe("abc")
  })
})
