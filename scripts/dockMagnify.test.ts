import { describe, expect, test } from "bun:test";
import { magnificationAt, parseMagnificationSize } from "../src/dockMagnify";

describe("dock magnification", () => {
	test("peaks under the cursor and fades to 1 at the edge of its reach", () => {
		expect(magnificationAt(0, 90, 1.6)).toBeCloseTo(1.6);
		expect(magnificationAt(90, 90, 1.6)).toBe(1);
		expect(magnificationAt(500, 90, 1.6)).toBe(1);
	});

	test("shrinks steadily with distance", () => {
		const near = magnificationAt(20, 90, 2);
		const far = magnificationAt(60, 90, 2);
		expect(near).toBeGreaterThan(far);
		expect(far).toBeGreaterThan(1);
	});

	test("never divides by a zero reach", () => {
		expect(magnificationAt(0, 0, 2)).toBe(1);
	});

	test("clamps the size setting and defaults bad values", () => {
		expect(parseMagnificationSize("1.8")).toBe(1.8);
		expect(parseMagnificationSize(3)).toBe(2);
		expect(parseMagnificationSize("1")).toBe(1.2);
		expect(parseMagnificationSize(null)).toBe(1.6);
		expect(parseMagnificationSize("big")).toBe(1.6);
	});
});
