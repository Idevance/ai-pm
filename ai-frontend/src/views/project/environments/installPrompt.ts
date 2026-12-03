import type { Device } from "@/api/devices";

export type InstallToolSlug = "codex" | "z-code" | "trae" | "dsh" | "generic";

export const INSTALL_TOOL_SLUGS: InstallToolSlug[] = [
  "codex",
  "z-code",
  "trae",
  "dsh",
  "generic"
];

/**
 * Resolve absolute install guide URL for pasting into an external AI Agent.
 * Falls back to `/api/install/<tool>` when origin is unavailable (e.g. happy-dom).
 */
export function buildInstallGuideUrl(
  toolSlug: string,
  guidePathOrOrigin?: { apiBase?: string; origin?: string }
): string {
  const slug = toolSlug.trim() || "codex";
  const apiBase = (
    guidePathOrOrigin?.apiBase ??
    import.meta.env.VITE_API_BASE ??
    "/api"
  ).replace(/\/+$/, "");
  const path = `${apiBase}/install/${encodeURIComponent(slug)}`;

  const explicitOrigin = guidePathOrOrigin?.origin;
  const rawOrigin =
    explicitOrigin !== undefined
      ? explicitOrigin
      : typeof window !== "undefined" && window.location?.origin
        ? window.location.origin
        : "";
  const origin =
    rawOrigin && rawOrigin !== "null" ? rawOrigin.replace(/\/+$/, "") : "";
  return origin ? `${origin}${path}` : path;
}

export interface AgentPromptOptions {
  toolSlug: string;
  platform: Device["platform"];
  projectId?: string;
  origin?: string;
  apiBase?: string;
  t: (key: string, params?: Record<string, string>) => string;
}

/**
 * Build a self-contained, credential-free prompt that users can paste directly
 * into an AI coding agent to install & verify both MCP and `ai-pm-runner`.
 */
export function buildAgentInstallPrompt(options: AgentPromptOptions): string {
  const guideUrl = buildInstallGuideUrl(options.toolSlug, {
    origin: options.origin,
    apiBase: options.apiBase
  });
  const basePrompt = options.t("environments.wizard.agentPrompt", {
    guideUrl,
    platform: options.platform
  });
  const projectId = options.projectId?.trim();
  if (!projectId) {
    return basePrompt;
  }
  const projectLine = options.t("environments.wizard.agentPromptProjectLine", {
    projectId
  });
  return `${basePrompt}\n${projectLine}`;
}

/** Human-readable binary size label (e.g. `5.8 MB`). */
export function formatBinarySize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}
