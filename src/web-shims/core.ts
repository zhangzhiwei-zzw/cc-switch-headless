// 浏览器端的 `@tauri-apps/api/core` 替身。
//
// 只在 web 构建（`CC_SWITCH_WEB=1`）下由 vite alias 生效；桌面构建仍然使用真正的
// Tauri API。语义与 Tauri 对齐：命令失败时以**纯字符串** reject（前端各处按字符串
// 处理错误），成功时返回 data。
//
// 服务端分发表见 `src-tauri/src/web/routes.rs`。

import i18n from "i18next";
import type { TranscriptChunk } from "@/types";
import { webFetch } from "@/lib/webConnection";
import {
  parseInvokeResponse,
  validateCommandArgs,
  validateCommandResult,
} from "@/lib/api/commandSchemas";

export type InvokeArgs = Record<string, unknown> | undefined;

export interface ServerEnv {
  version: string;
  homeDir: string | null;
  configDir: string | null;
}

let envPromise: Promise<ServerEnv> | null = null;

/** 宿主信息（版本、home、配置目录），由服务端 `/api/env` 提供。 */
export function serverEnv(): Promise<ServerEnv> {
  envPromise ??= webFetch("/api/env")
    .then(async (response) => {
      if (!response.ok) throw new Error(String(response.status));
      const raw = (await response.json()) as Record<string, unknown>;
      if (
        typeof raw.version !== "string" ||
        !raw.version ||
        typeof raw.configDir !== "string" ||
        !raw.configDir
      )
        throw new Error("Invalid server environment");
      return {
        version: raw.version,
        homeDir: typeof raw.homeDir === "string" ? raw.homeDir : null,
        configDir: raw.configDir,
      };
    })
    .catch(() => {
      envPromise = null;
      return { version: "", homeDir: null, configDir: null };
    });
  return envPromise;
}

/** 直接调服务端的命令（不经过浏览器干预分支）。 */
async function callServer<T>(cmd: string, args: InvokeArgs): Promise<T> {
  validateCommandArgs(cmd, args ?? {});
  const response = await webFetch(
    "/api/invoke",
    {
      method: "POST",
      credentials: "same-origin",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ cmd, args: args ?? {} }),
    },
    /^(install|update_skill|import_|restore_|sync_|rebuild_|testUsageScript|queryProviderUsage)/.test(
      cmd,
    )
      ? 300_000
      : 60_000,
  );

  const requestId = response.headers.get("X-Request-Id");
  try {
    if (!response.ok) throw `调用 ${cmd} 失败: HTTP ${response.status}`;
    const payload = parseInvokeResponse(cmd, await response.json());
    if (!payload.ok) throw payload.error;
    validateCommandResult(cmd, payload.data);
    return payload.data as T;
  } catch (error) {
    throw `${String(error)}${requestId ? ` [request ${requestId}]` : ""}`;
  }
}

/**
 * 保存文件对话框 → 服务端导出路径。
 *
 * 浏览器不能给服务端选路径，于是让服务端在自己的 `<配置目录>/exports/` 里分配一个
 * 文件名；导出成功后 [`interceptBrowserCommand`] 会把该文件下载下来。
 */
async function allocateExportPath(defaultName: string): Promise<string> {
  return callServer<string>("web_allocate_export_path", { defaultName });
}

/** 打开文件对话框 → 浏览器选文件 → 上传到服务端 → 返回服务端路径。 */
function pickAndUploadFile(): Promise<string | null> {
  return new Promise((resolve, reject) => {
    const input = document.createElement("input");
    input.type = "file";
    input.accept = ".sql,.zip,.skill,.json,.toml,.zip";
    input.style.display = "none";

    const cleanup = () => input.remove();

    input.onchange = async () => {
      const file = input.files?.[0];
      cleanup();
      if (!file) {
        resolve(null);
        return;
      }
      try {
        const response = await webFetch(
          `/api/upload?name=${encodeURIComponent(file.name)}`,
          { method: "POST", credentials: "same-origin", body: file },
          0,
        );
        if (!response.ok) {
          throw `上传失败: HTTP ${response.status}`;
        }
        const payload = (await response.json()) as { path?: string };
        resolve(typeof payload.path === "string" ? payload.path : null);
      } catch (error) {
        reject(error);
      }
    };

    // 用户取消选择：新浏览器会发 cancel；旧的没有就把 promise 挂在那里，
    // 界面停留在"等待选择"，不会产生错误提示。
    input.oncancel = () => {
      cleanup();
      resolve(null);
    };

    document.body.appendChild(input);
    input.click();
  });
}

/** 导出到服务端路径后，触发浏览器下载同一个文件。 */
async function exportAndDownload(args: InvokeArgs): Promise<unknown> {
  const filePath = typeof args?.filePath === "string" ? args.filePath : "";
  const result = await callServer<unknown>("export_config_to_file", {
    filePath,
  });

  if (filePath) {
    const link = document.createElement("a");
    link.href = `/api/download?path=${encodeURIComponent(filePath)}`;
    link.download = "";
    link.style.display = "none";
    document.body.appendChild(link);
    link.click();
    link.remove();
  }
  return result;
}

/**
 * `stream_session_messages`：浏览器里没有 Tauri 的 `Channel`。
 *
 * 服务端解析会话后，通过 NDJSON 按 Header → Messages → Done 发送，浏览器逐批消费。
 */
async function streamSessionMessages(args: InvokeArgs): Promise<void> {
  const channel = args?.onChunk as Channel<unknown> | undefined;
  const providerId =
    typeof args?.providerId === "string" ? args.providerId : "";
  const sourcePath =
    typeof args?.sourcePath === "string" ? args.sourcePath : "";

  const signal = args?.signal as AbortSignal | undefined;
  const controller = new AbortController();
  const cancel = () => controller.abort(signal?.reason);
  if (signal?.aborted) cancel();
  else signal?.addEventListener("abort", cancel, { once: true });
  const timeout = setTimeout(() => controller.abort(), 120_000);
  let requestId: string | null = null;
  try {
    const response = await webFetch(
      "/api/session-transcript",
      {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ providerId, sourcePath }),
        signal: controller.signal,
      },
      0,
    );
    requestId = response.headers.get("X-Request-Id");
    if (response.status === 429)
      throw new Error(i18n.t("webConnection.sessionBusy"));
    if (!response.ok || !response.body)
      throw new Error(`会话读取失败: HTTP ${response.status}`);
    const reader = response.body
      .pipeThrough(new TextDecoderStream())
      .getReader();
    let pending = "";
    let done = false;
    // Batch adjacent messages within one network read, preserving offsets and
    // flushing before control frames. Never delay the first visible read.
    let batch: Extract<TranscriptChunk, { type: "messages" }> | undefined;
    const flush = () => {
      if (batch) channel?.onmessage?.(batch);
      batch = undefined;
    };
    try {
      while (true) {
        const result = await reader.read();
        if (result.done) break;
        pending += result.value;
        let newline: number;
        while ((newline = pending.indexOf("\n")) >= 0) {
          const line = pending.slice(0, newline);
          pending = pending.slice(newline + 1);
          if (!line.trim()) continue;
          const chunk = JSON.parse(line) as TranscriptChunk;
          if (chunk.type === "messages") {
            if (
              batch &&
              batch.start + batch.messages.length === chunk.start &&
              batch.messages.length < 1000
            ) {
              batch.messages.push(...chunk.messages);
            } else {
              flush();
              batch = chunk;
            }
            continue;
          }
          flush();
          if (chunk.type === "error") throw new Error(chunk.message);
          channel?.onmessage?.(chunk);
          if (chunk.type === "done") done = true;
        }
        flush();
      }
      if (!done) throw new Error("会话传输中断，请重试");
    } finally {
      await reader.cancel().catch(() => {});
      reader.releaseLock();
    }
  } catch (error) {
    if (signal?.aborted) throw signal.reason;
    const message = `${controller.signal.aborted ? "TimeoutError" : String(error)}${requestId ? ` [request ${requestId}]` : ""}`;
    channel?.onmessage?.({ type: "error", message });
    throw message;
  } finally {
    clearTimeout(timeout);
    signal?.removeEventListener("abort", cancel);
  }
}

/** 浏览器能直接完成的命令不走服务端。 */
const NOT_INTERCEPTED = Symbol("not-intercepted");

function interceptBrowserCommand(cmd: string, args: InvokeArgs): unknown {
  switch (cmd) {
    case "open_external": {
      const url = args?.url;
      if (typeof url === "string" && url.length > 0) {
        window.open(url, "_blank", "noopener,noreferrer");
      }
      return true;
    }
    case "copy_text_to_clipboard": {
      const text = args?.text;
      if (typeof text !== "string") {
        throw "剪贴板内容不合法";
      }
      if (!navigator.clipboard) {
        throw "浏览器不支持剪贴板写入";
      }
      return navigator.clipboard.writeText(text).then(() => true);
    }
    // 文件对话框：换成浏览器选文件 / 服务端分配导出路径
    case "save_file_dialog": {
      const defaultName =
        typeof args?.defaultName === "string"
          ? args.defaultName
          : "cc-switch-export.sql";
      return allocateExportPath(defaultName);
    }
    case "open_file_dialog":
    case "open_zip_file_dialog": {
      return pickAndUploadFile();
    }
    case "export_config_to_file": {
      return exportAndDownload(args);
    }
    // 会话流式读取：把 NDJSON 分块投递给 Channel 回调
    case "stream_session_messages": {
      return streamSessionMessages(args);
    }
    default:
      return NOT_INTERCEPTED;
  }
}

export async function invoke<T>(cmd: string, args?: InvokeArgs): Promise<T> {
  const intercepted = interceptBrowserCommand(cmd, args);
  if (intercepted !== NOT_INTERCEPTED) {
    return (await intercepted) as T;
  }
  return callServer<T>(cmd, args);
}

/** web 模式一律返回 false，供 `windowActivity`、窗口控件等走浏览器回退路径。 */
export function isTauri(): boolean {
  return false;
}

/**
 * `Channel` 替身。
 *
 * 流式命令通过认证后的 NDJSON HTTP 响应逐批传递。
 */
export class Channel<T> {
  onmessage?: (message: T) => void;

  toJSON(): Record<string, unknown> {
    return { __ccswitchChannel: true };
  }
}

/** 资源协议在浏览器里不存在，原样返回路径。 */
export function convertFileSrc(filePath: string): string {
  return filePath;
}
