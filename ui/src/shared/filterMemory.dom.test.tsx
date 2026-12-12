// @vitest-environment happy-dom
//
// How long a list's filters are remembered is one setting for every list
// (#447): never, until the client closes, or also across a restart.

import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AppCommand, FilterMemory } from "../ipc/bindings";
import { seedStore, sentCommands } from "../testing/mounted";
import {
  filterMemoryChanged,
  rememberFilter,
  rememberedFilter,
  resetFilterMemoryForTests,
  useForgetFiltersOnLeave,
  useRememberedFilter,
} from "./filterMemory";

vi.mock("../ipc/client");

afterEach(() => {
  vi.useRealTimers();
  resetFilterMemoryForTests();
});

function withMemory(filterMemory: FilterMemory, rememberedFilters: Record<string, string> = {}) {
  seedStore((state) => ({
    ...state,
    settings: {
      ...state.settings,
      general: { ...state.settings.general, filterMemory },
      browsing: { ...state.settings.browsing, rememberedFilters },
    },
  }));
}

/** Only changed keys travel to the settings service. */
function storedWrites(): Array<Record<string, string | null>> {
  return sentCommands().flatMap((command: AppCommand) =>
    command.kind === "Settings" && command.command.type === "patchRememberedFilters"
      ? [command.command.payload.changes]
      : []);
}

function expectClear() {
  expect(sentCommands()).toContainEqual({ kind: "Settings", command: { type: "clearRememberedFilters" } });
}

/** Type into a remembered search, leave the tab, and open it again. */
function typeLeaveAndReturn(text: string) {
  const first = renderHook(() => useRememberedFilter("test.search", ""));
  act(() => first.result.current[1](text));
  first.unmount();
  return renderHook(() => useRememberedFilter("test.search", "")).result.current[0];
}

describe("remembered filters", () => {
  it("start unfiltered on every visit when filters are never remembered", () => {
    withMemory("never");
    expect(typeLeaveAndReturn("seton")).toBe("");
    expect(storedWrites()).toEqual([]);
  });

  it("survive leaving the tab for the session, without writing the settings file", () => {
    withMemory("session");
    expect(typeLeaveAndReturn("seton")).toBe("seton");
    expect(storedWrites()).toEqual([]);
  });

  it("are written down for the next start when the setting keeps them that long", () => {
    withMemory("restart", { "other.list": "\"kept\"" });
    expect(typeLeaveAndReturn("seton")).toBe("seton");
    expect(storedWrites()).toEqual([{ "test.search": "\"seton\"" }]);
  });

  it("send independent writes before either list receives a settings event", () => {
    withMemory("restart");
    rememberFilter("maps", "gap");
    rememberFilter("mods", "ui");
    rememberFilter("maps", "");
    expect(storedWrites()).toEqual([{ maps: '"gap"' }, { mods: '"ui"' }, { maps: '""' }]);
  });

  it("are read back after a restart only when the setting keeps them that long", () => {
    withMemory("restart", { "test.search": "\"seton\"" });
    expect(rememberedFilter("test.search", "")).toBe("seton");
    resetFilterMemoryForTests();
    withMemory("session", { "test.search": "\"seton\"" });
    expect(rememberedFilter("test.search", "")).toBe("");
  });

  it("ignore a stored copy of the wrong shape", () => {
    withMemory("restart", { "test.search": "42", broken: "{" });
    const isText = (value: unknown) => typeof value === "string";
    expect(rememberedFilter("test.search", "", isText)).toBe("");
    expect(rememberedFilter("broken", "fallback")).toBe("fallback");
  });

  it("write the session down when the setting changes to keep them across a restart", () => {
    withMemory("session");
    typeLeaveAndReturn("seton");
    filterMemoryChanged("restart");
    expect(storedWrites()).toEqual([{ "test.search": "\"seton\"" }]);
  });

  it("are all dropped when the setting changes to never", () => {
    withMemory("session");
    typeLeaveAndReturn("seton");
    filterMemoryChanged("never");
    withMemory("never");
    expect(rememberedFilter("test.search", "")).toBe("");
    expectClear();
  });

  it("always keep the play tab's game list, whatever the setting says", () => {
    // #648: the setting is for every other list.
    withMemory("never", { "play.search": "\"seton\"", "test.search": "\"gap\"" });
    expect(rememberedFilter("play.search", "")).toBe("seton");
    expect(rememberedFilter("test.search", "")).toBe("");
    const play = renderHook(() => useRememberedFilter("play.search", "seton"));
    act(() => play.result.current[1]("dual gap"));
    play.unmount();
    expect(rememberedFilter("play.search", "")).toBe("dual gap");
  });

  it("keep the play tab's game list when the setting changes away from a restart", () => {
    withMemory("restart", { "play.search": "\"seton\"", "test.search": "\"gap\"" });
    filterMemoryChanged("never");
    expectClear();
    // Even before the clear reaches the store, switching back cannot resurrect the old value.
    filterMemoryChanged("restart");
    expect(rememberedFilter("test.search", "")).toBe("");
    expect(rememberedFilter("play.search", "")).toBe("seton");
  });

  it("clear a list's own preference on leaving the tab only when never remembered", () => {
    for (const memory of ["never", "session", "restart"] as const) {
      withMemory(memory);
      const forget = vi.fn();
      renderHook(() => useForgetFiltersOnLeave(forget)).unmount();
      expect(forget).toHaveBeenCalledTimes(memory === "never" ? 1 : 0);
    }
  });
});
