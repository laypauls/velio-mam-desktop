// Categories: Happy (T-ui-tmdb-09 logo + text, 10 TMDB permission wording) / Business rule (10b other plugins keep the original wording)
import { render, screen } from "@testing-library/react"
import { describe, expect, it, vi } from "vitest"
import "@/i18n"
import { tmdbPlugin } from "@/test/tmdb"
import { PluginEnableConsentDialog } from "../PluginEnableConsentDialog"
import { TMDB_ATTRIBUTION_TEXT, TmdbAttribution } from "./TmdbAttribution"

function renderEnable(permissions: Parameters<typeof tmdbPlugin>[0]) {
  render(<PluginEnableConsentDialog plugin={tmdbPlugin(permissions)} open pending={false} error={null} onConfirm={vi.fn()} onCancel={vi.fn()} />)
}

describe("TmdbAttribution", () => {
  it("T-ui-tmdb-09 [Happy] renders the attribution text with the TMDB logo image", () => {
    render(<TmdbAttribution />)
    expect(screen.getByText(TMDB_ATTRIBUTION_TEXT)).toBeInTheDocument()
    const logo = screen.getByRole("img", { name: "TMDB" })
    expect(logo.getAttribute("src")).toBeTruthy() // 작은 SVG 는 Vite 가 data: URL 로 인라인한다(CSP img-src data: 허용)
  })
})

describe("enable consent dialog wording", () => {
  it("T-ui-tmdb-10 [Happy] meta.tmdb plugin shows the lookup-on-behalf wording instead of the blanket network denial", () => {
    renderEnable({ permissions: ["meta.tmdb"] })
    expect(screen.getByText("원본 파일 수정·프로그램 실행 권한과 임의 네트워크 접속은 제공되지 않습니다. TMDB 조회는 앱이 대신 수행합니다.")).toBeInTheDocument()
    expect(screen.queryByText("원본 파일 수정·네트워크·프로그램 실행 권한은 제공되지 않습니다.")).not.toBeInTheDocument()
  })

  it("T-ui-tmdb-10b [Business rule] a plugin without meta.tmdb keeps the original wording", () => {
    renderEnable({ permissions: ["kv.read"] })
    expect(screen.getByText("원본 파일 수정·네트워크·프로그램 실행 권한은 제공되지 않습니다.")).toBeInTheDocument()
    expect(screen.queryByText(/TMDB 조회는 앱이 대신/)).not.toBeInTheDocument()
  })
})
