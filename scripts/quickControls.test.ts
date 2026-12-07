import { describe, expect, test } from "bun:test";
import {
	BUTTON_IDS,
	DEFAULT_BUTTONS,
	nextPowerMode,
	parseControlList,
	toggleControl
} from "../src/quickControls";

describe("control center controls", () => {
	test("reads a saved list and drops unknown or repeated ids", () => {
		expect(parseControlList('["lock","nope","lock","dnd"]', BUTTON_IDS, DEFAULT_BUTTONS)).toEqual([
			"lock",
			"dnd"
		]);
		expect(parseControlList(["mic"], BUTTON_IDS, DEFAULT_BUTTONS)).toEqual(["mic"]);
	});

	test("falls back to the defaults when unset or unreadable, but keeps an empty choice", () => {
		expect(parseControlList(null, BUTTON_IDS, DEFAULT_BUTTONS)).toEqual(DEFAULT_BUTTONS);
		expect(parseControlList("{bad", BUTTON_IDS, DEFAULT_BUTTONS)).toEqual(DEFAULT_BUTTONS);
		expect(parseControlList("[]", BUTTON_IDS, DEFAULT_BUTTONS)).toEqual([]);
	});

	test("toggling keeps the catalog's order", () => {
		expect(toggleControl(["restart", "dnd"], "lock", BUTTON_IDS)).toEqual(["dnd", "lock", "restart"]);
		expect(toggleControl(["dnd", "lock"], "dnd", BUTTON_IDS)).toEqual(["lock"]);
	});

	test("power mode cycles efficiency, balanced, performance", () => {
		expect(nextPowerMode("efficiency")).toBe("balanced");
		expect(nextPowerMode("balanced")).toBe("performance");
		expect(nextPowerMode("performance")).toBe("efficiency");
	});
});
