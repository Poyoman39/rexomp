import { expect, test } from "claude-code/testing";
import { parseRepoStatus } from "../hooks/lib.ts";

test("a renamed file is listed once, without its source path", () => {
	expect(parseRepoStatus("R  new name.ts\0Rold.ts\0 M a.ts\0")).toEqual([
		{ code: "R ", file: "new name.ts" },
		{ code: " M", file: "a.ts" },
	]);
});
