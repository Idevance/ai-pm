import { describe, expect, it } from "vitest";
import {
  buildAgentInstallPrompt,
  buildInstallGuideUrl,
  formatBinarySize
} from "./installPrompt";

describe("installPrompt", () => {
  it("拼接包含 origin 与 /api/install/<tool> 的完整引导 URL", () => {
    expect(
      buildInstallGuideUrl("codex", {
        origin: "http://192.168.2.145:8092",
        apiBase: "/api"
      })
    ).toBe("http://192.168.2.145:8092/api/install/codex");

    expect(
      buildInstallGuideUrl("z-code", {
        origin: "http://192.168.2.145:8092/",
        apiBase: "/api/"
      })
    ).toBe("http://192.168.2.145:8092/api/install/z-code");
  });

  it("origin 缺失时回落相对路径", () => {
    expect(buildInstallGuideUrl("codex", { origin: "", apiBase: "/api" })).toBe(
      "/api/install/codex"
    );
  });

  it("生成带引导地址与可选项目 ID 的 AI Agent 提示词", () => {
    const t = (key: string, params?: Record<string, string>) => {
      if (key === "environments.wizard.agentPrompt") {
        return `READ ${params?.guideUrl} ON ${params?.platform}`;
      }
      if (key === "environments.wizard.agentPromptProjectLine") {
        return `PROJECT=${params?.projectId}`;
      }
      return key;
    };

    const withoutProject = buildAgentInstallPrompt({
      toolSlug: "codex",
      platform: "windows",
      origin: "http://192.168.2.145:8092",
      apiBase: "/api",
      t
    });
    expect(withoutProject).toBe(
      "READ http://192.168.2.145:8092/api/install/codex ON windows"
    );

    const withProject = buildAgentInstallPrompt({
      toolSlug: "codex",
      platform: "linux",
      projectId: "prj-123",
      origin: "http://192.168.2.145:8092",
      apiBase: "/api",
      t
    });
    expect(withProject).toContain(
      "http://192.168.2.145:8092/api/install/codex"
    );
    expect(withProject).toContain("PROJECT=prj-123");
  });

  it("格式化二进制体积", () => {
    expect(formatBinarySize(512)).toBe("512 B");
    expect(formatBinarySize(2048)).toBe("2.0 KB");
    expect(formatBinarySize(6 * 1024 * 1024)).toBe("6.0 MB");
  });
});
