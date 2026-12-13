import { ReadableStream, TextDecoderStream } from "node:stream/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  getWebConnectionStatus,
  setWebConnectionStatus,
  webFetch,
} from "@/lib/webConnection";
import { join } from "@/web-shims/path";
import { invoke, serverEnv } from "@/web-shims/core";

describe("Web transport connection state", () => {
  beforeEach(() => setWebConnectionStatus("ready"));
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });
  it("joins paths using the server root even on a different client OS", async () => {
    expect(await join("C:\\Users\\me", "config", "a/b")).toBe(
      "C:\\Users\\me\\config\\a\\b",
    );
    expect(await join("/home/user", "config")).toBe("/home/user/config");
    expect(await join("/home", "D:\\data", "app")).toBe("D:\\data\\app");
    expect(await join("\\\\host\\share", "app")).toBe("\\\\host\\share\\app");
  });
  it("shares environment requests but retries failures and malformed responses", async () => {
    const env = { version: "4.0.53", homeDir: "/home", configDir: "/config" };
    const fetch = vi
      .fn()
      .mockResolvedValueOnce(new Response(null, { status: 503 }))
      .mockResolvedValueOnce(new Response("{}"))
      .mockResolvedValueOnce(new Response(JSON.stringify(env)));
    vi.stubGlobal("fetch", fetch);
    await Promise.all([serverEnv(), serverEnv()]);
    expect(fetch).toHaveBeenCalledTimes(1);
    expect((await serverEnv()).version).toBe("");
    expect(await serverEnv()).toEqual(env);
    expect(await serverEnv()).toEqual(env);
    expect(fetch).toHaveBeenCalledTimes(3);
  });
  it("aborts an abandoned stream without marking the server offline", async () => {
    const controller = new AbortController();
    const onmessage = vi.fn();
    vi.stubGlobal(
      "fetch",
      vi.fn(
        (_url, init: RequestInit) =>
          new Promise((_resolve, reject) => {
            init.signal!.addEventListener("abort", () =>
              reject(init.signal!.reason),
            );
          }),
      ),
    );
    const pending = invoke("stream_session_messages", {
      signal: controller.signal,
      onChunk: { onmessage },
    });
    controller.abort();
    await expect(pending).rejects.toMatchObject({ name: "AbortError" });
    expect(onmessage).not.toHaveBeenCalled();
    expect(getWebConnectionStatus()).toBe("ready");
  });
  it("preserves message order and rejects truncated NDJSON", async () => {
    const onmessage = vi.fn();
    const body = [
      { type: "header", total: 2 },
      { type: "messages", start: 0, messages: ["a"] },
      { type: "messages", start: 1, messages: ["b"] },
    ]
      .map((x) => JSON.stringify(x) + "\n")
      .join("");
    vi.stubGlobal("TextDecoderStream", TextDecoderStream);
    const stream = new ReadableStream({
      start(controller) {
        controller.enqueue(new TextEncoder().encode(body));
        controller.close();
      },
    });
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue({
        ok: true,
        status: 200,
        headers: new Headers(),
        body: stream,
      }),
    );
    await expect(
      invoke("stream_session_messages", { onChunk: { onmessage } }),
    ).rejects.toContain("传输中断");
    expect(
      onmessage.mock.calls
        .filter(([c]) => c.type === "messages")
        .flatMap(([c]) => c.messages),
    ).toEqual(["a", "b"]);
    expect(onmessage.mock.calls.at(-1)?.[0].type).toBe("error");
  });
  it("a command 401 invalidates the shared session", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(new Response(null, { status: 401 })),
    );
    await expect(invoke("get_providers")).rejects.toContain("HTTP 401");
    expect(getWebConnectionStatus()).toBe("unauthorized");
  });
  it("a business error does not pretend the server is disconnected", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(
        new Response(JSON.stringify({ ok: false, error: "Invalid provider" }), {
          headers: { "Content-Type": "application/json" },
        }),
      ),
    );
    await expect(invoke("add_provider")).rejects.toBe("Invalid provider");
    expect(getWebConnectionStatus()).toBe("ready");
  });
  it("includes the diagnostic request ID without changing connection state", async () => {
    const requestId = "f46c88b7-18d4-4e10-93e4-6004be2df76c";
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(
        new Response(JSON.stringify({ ok: false, error: "Invalid provider" }), {
          headers: {
            "Content-Type": "application/json",
            "X-Request-Id": requestId,
          },
        }),
      ),
    );
    await expect(invoke("add_provider")).rejects.toBe(
      `Invalid provider [request ${requestId}]`,
    );
    expect(getWebConnectionStatus()).toBe("ready");
  });
  it("a late unauthorized response preserves an existing capability failure", async () => {
    setWebConnectionStatus("incompatible");
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(new Response(null, { status: 401 })),
    );
    await webFetch("/api/invoke");
    expect(getWebConnectionStatus()).toBe("incompatible");
  });
  it("never automatically retries a failed mutation", async () => {
    const fetch = vi.fn().mockRejectedValue(new TypeError("Disconnected"));
    vi.stubGlobal("fetch", fetch);
    await expect(invoke("add_provider", { id: "draft" })).rejects.toThrow();
    expect(fetch).toHaveBeenCalledTimes(1);
    expect(getWebConnectionStatus()).toBe("offline");
  });
  it("times out an unresponsive capability probe", async () => {
    vi.useFakeTimers();
    vi.stubGlobal(
      "fetch",
      vi.fn(
        (_input, init: RequestInit) =>
          new Promise((_resolve, reject) =>
            init.signal?.addEventListener("abort", () =>
              reject(new DOMException("Timed out", "AbortError")),
            ),
          ),
      ),
    );
    const result = expect(webFetch("/api/capabilities")).rejects.toThrow();
    await vi.advanceTimersByTimeAsync(15_000);
    await result;
    expect(getWebConnectionStatus()).toBe("offline");
  });
});
