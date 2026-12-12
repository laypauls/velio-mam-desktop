// Categories: Happy (T-ui-settings-04 collapsed default / 05 keyboard open / 07 preview) / Boundary (T-ui-settings-06 empty) / Business rule (T-ui-settings-08 not persisted, 09 badge)
import { render, screen, within } from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import { describe, expect, it } from "vitest"
import "@/i18n"
import { SettingsAdvanced } from "./SettingsAdvanced"

const NAMES = ["동시 스캔 수 (최대)", "재생 중 이동 폭"]

function renderAdvanced(props: { names?: string[]; changed?: boolean } = {}) {
  return render(
    <SettingsAdvanced names={props.names ?? NAMES} changed={props.changed}>
      <p>고급 항목 본문</p>
    </SettingsAdvanced>,
  )
}

describe("SettingsAdvanced", () => {
  it("T-ui-settings-04 [Happy] is collapsed by default: aria-expanded=false, count in the title, body not rendered", () => {
    // Arrange + Act
    renderAdvanced()
    // Assert
    const trigger = screen.getByRole("button", { name: /^고급 설정 \(2\)/ })
    expect(trigger).toHaveAttribute("aria-expanded", "false")
    expect(screen.queryByText("고급 항목 본문")).not.toBeInTheDocument()
  })

  it("T-ui-settings-05 [Happy] opens and closes with Enter and Space, aria-expanded follows", async () => {
    // Arrange
    const user = userEvent.setup()
    renderAdvanced()
    const trigger = screen.getByRole("button", { name: /^고급 설정/ })
    trigger.focus()
    // Act 1: Enter
    await user.keyboard("{Enter}")
    // Assert 1
    expect(trigger).toHaveAttribute("aria-expanded", "true")
    expect(screen.getByText("고급 항목 본문")).toBeInTheDocument()
    // Act 2: Space 로 닫기
    await user.keyboard(" ")
    // Assert 2
    expect(trigger).toHaveAttribute("aria-expanded", "false")
    expect(screen.queryByText("고급 항목 본문")).not.toBeInTheDocument()
  })

  it("T-ui-settings-06 [Boundary] renders nothing when there are no items", () => {
    // Arrange + Act
    const { container } = renderAdvanced({ names: [] })
    // Assert
    expect(container).toBeEmptyDOMElement()
    expect(screen.queryByRole("button", { name: /고급 설정/ })).not.toBeInTheDocument()
  })

  it("T-ui-settings-07 [Happy] previews the item names on the collapsed line", () => {
    // Arrange + Act
    renderAdvanced()
    // Assert
    expect(screen.getByText("동시 스캔 수 (최대) · 재생 중 이동 폭")).toBeInTheDocument()
  })

  it("T-ui-settings-08 [Business rule] the open state is not persisted — a new mount starts collapsed again", async () => {
    // Arrange
    const user = userEvent.setup()
    const first = renderAdvanced()
    await user.click(screen.getByRole("button", { name: /^고급 설정/ }))
    expect(screen.getByText("고급 항목 본문")).toBeInTheDocument()
    first.unmount()
    // Act
    renderAdvanced()
    // Assert
    expect(screen.getByRole("button", { name: /^고급 설정/ })).toHaveAttribute("aria-expanded", "false")
  })

  it("T-ui-settings-09 [Business rule] shows 변경됨 only when changed, on the collapsed and the open line", async () => {
    // Arrange
    const user = userEvent.setup()
    const { rerender } = renderAdvanced({ changed: false })
    expect(screen.queryByText("변경됨")).not.toBeInTheDocument()
    // Act 1
    rerender(
      <SettingsAdvanced names={NAMES} changed>
        <p>고급 항목 본문</p>
      </SettingsAdvanced>,
    )
    // Assert 1: 접힌 상태
    expect(within(screen.getByRole("button", { name: /^고급 설정/ })).getByText("변경됨")).toBeInTheDocument()
    // Act 2 + Assert 2: 펼친 상태에서도 유지
    await user.click(screen.getByRole("button", { name: /^고급 설정/ }))
    expect(screen.getByText("변경됨")).toBeInTheDocument()
  })
})
