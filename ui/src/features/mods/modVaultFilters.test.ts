import { describe, expect, it } from "vitest";
import { MOD_PRESET_BUTTONS, MOD_PRESETS, effectiveModType, nextModType, shownModPreset } from "./modVaultFilters";

describe("the mod type quick filters (#812)", () => {
  it("narrows to the type ticked and widens again when it is unticked", () => {
    expect(nextModType("all", "ui")).toBe("ui");
    expect(nextModType("ui", "ui")).toBe("all");
    expect(nextModType("sim", "sim")).toBe("all");
  });

  it("ticks one type off when the other is ticked", () => {
    expect(nextModType("ui", "sim")).toBe("sim");
    expect(nextModType("sim", "ui")).toBe("ui");
  });

  it("reads the retired ui preset as Highest rated with UI mods ticked", () => {
    expect(effectiveModType("ui", "all")).toBe("ui");
    expect(shownModPreset("ui")).toBe("rating");
    expect(effectiveModType("newest", "sim")).toBe("sim");
    expect(shownModPreset("newest")).toBe("newest");
  });

  it("no longer draws the ui preset, but can still name it for a saved search", () => {
    expect(MOD_PRESET_BUTTONS.map(([key]) => key)).not.toContain("ui");
    expect(MOD_PRESETS.map(([key]) => key)).toContain("ui");
  });
});
