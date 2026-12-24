import { describe, expect, test } from "vitest";
import type { VolunteersApiV1AttendanceSchemasAttendanceItem as AttendanceItem } from "@/client/types.gen";
import {
  attendanceTsv,
  getAttendanceSortRank,
  getAttendanceView,
  parseAttendanceSearch,
} from "@/utils/attendance";

function makeItem(overrides: Partial<AttendanceItem> = {}): AttendanceItem {
  return {
    user_day_id: 1,
    day_id: 1,
    day_name: "Day 1",
    user_id: 1,
    user_name: "Alice",
    user_telegram: null,
    isu_id: 123456,
    position_id: 1,
    position_name: "Operator",
    hall_id: null,
    hall_name: null,
    attendance: "yes",
    assessments: [],
    ...overrides,
  };
}

describe("getAttendanceSortRank", () => {
  test("orders statuses by design rank", () => {
    const ranks = [
      getAttendanceSortRank("yes"),
      getAttendanceSortRank("confirmed"),
      getAttendanceSortRank("late"),
      getAttendanceSortRank("sick"),
      getAttendanceSortRank("no"),
      getAttendanceSortRank("unknown"),
    ];
    for (let i = 1; i < ranks.length; i++) {
      expect(ranks[i]).toBeGreaterThan(ranks[i - 1]);
    }
  });

  test("puts a missing record after all statuses", () => {
    expect(getAttendanceSortRank(undefined)).toBeGreaterThan(
      getAttendanceSortRank("unknown"),
    );
  });
});

const friday = makeItem({
  day_id: 1,
  day_name: "Fri",
  hall_id: 7,
  hall_name: "A",
  attendance: "late",
});
const saturday = makeItem({
  day_id: 2,
  day_name: "Sat",
  position_id: 2,
  position_name: "Desk",
});
const sunday = makeItem({
  ...friday,
  day_id: 3,
  day_name: "Sun",
  attendance: "unknown",
});
const monday = makeItem({
  ...friday,
  day_id: 4,
  day_name: "Mon",
  hall_id: 8,
  hall_name: "B",
});
const bob = makeItem({
  user_id: 2,
  user_name: "Bob",
  day_id: 2,
  day_name: "Sat",
  isu_id: null,
});
const items = [monday, saturday, bob, friday, sunday];

describe("getAttendanceView", () => {
  test("groups by person and then by role and hall in order of first day", () => {
    const { volunteers, displayedDays } = getAttendanceView(items, {});
    expect(volunteers.map((v) => v.first.user_name)).toEqual(["Alice", "Bob"]);
    expect(displayedDays.map((day) => day.day_name)).toEqual([
      "Fri",
      "Sat",
      "Sun",
      "Mon",
    ]);
    const alice = volunteers[0];
    expect(alice.first).toBe(friday);
    expect(Array.from(alice.byDay.values())).toEqual([
      friday,
      saturday,
      sunday,
      monday,
    ]);
    expect(
      Array.from(alice.roles.values(), (role) =>
        Array.from(role.byDay.values()),
      ),
    ).toEqual([[friday, sunday], [saturday], [monday]]);
  });

  test("a single day keeps only its assignments and preserves tabs", () => {
    const { volunteers, days, displayedDays } = getAttendanceView(items, {
      day: 3,
    });
    expect(days).toHaveLength(4);
    expect(displayedDays.map((day) => day.day_id)).toEqual([3]);
    expect(volunteers).toHaveLength(1);
    expect(volunteers[0].roles.size).toBe(1);
    expect(volunteers[0].first).toBe(sunday);
  });

  test("all conditions must hold for one assignment", () => {
    const result = getAttendanceView(items, {
      positions: [2],
      statuses: ["late"],
    });
    expect(result.volunteers).toHaveLength(0);
    expect(result.displayedDays).toHaveLength(0);
    expect(result.days).toHaveLength(4);
  });

  test("multiple values, no hall, and unknown status only match real assignments", () => {
    const filters = {
      positions: [1, 2],
      halls: ["none", 7],
      statuses: ["yes", "unknown"],
    } as const;
    const { volunteers, displayedDays } = getAttendanceView(
      items,
      parseAttendanceSearch(filters),
    );
    expect(displayedDays.map((day) => day.day_name)).toEqual(["Sat", "Sun"]);
    expect(volunteers[0].first).toBe(saturday);
    expect(Array.from(volunteers[0].byDay.values())).toEqual([
      saturday,
      sunday,
    ]);
    expect(
      getAttendanceView(items, { statuses: ["unknown"] }).volunteers.map(
        (v) => v.first,
      ),
    ).toEqual([sunday]);
  });

  test("invalid and empty URL filters do not hide assignments", () => {
    expect(
      parseAttendanceSearch({
        day: -1,
        positions: ["foo"],
        halls: [],
        statuses: ["bad"],
      }),
    ).toEqual({});
    expect(
      parseAttendanceSearch({
        day: 3,
        positions: [2],
        halls: [7, "none"],
        statuses: ["confirmed"],
      }),
    ).toEqual({
      day: 3,
      positions: [2],
      halls: [7, "none"],
      statuses: ["confirmed"],
    });
  });
});

describe("attendanceTsv", () => {
  test("one row per person in display order, four columns per visible day, average of assessments", () => {
    const assessment = {
      assessment_id: 1,
      value: 0.25,
      author: null,
      comment: "private",
    };
    const rated = {
      ...saturday,
      user_telegram: "alice",
      assessments: [
        assessment,
        { ...assessment, assessment_id: 2, value: 0.5 },
      ],
    };
    const { volunteers, displayedDays } = getAttendanceView(
      [rated, bob, sunday, monday],
      { statuses: ["yes", "unknown"] },
    );
    const text = attendanceTsv(
      volunteers.reverse(),
      displayedDays,
      (key) => key,
    );
    expect(text.split("\n").map((row) => row.split("\t"))).toEqual([
      [
        "ISU ID",
        "Name",
        "Telegram",
        "Sat · Position",
        "Sat · Hall",
        "Sat · Status",
        "Sat · Assessment",
        "Sun · Position",
        "Sun · Hall",
        "Sun · Status",
        "Sun · Assessment",
      ],
      ["", "Bob", "", "Operator", "", "Yes", "", "", "", "", ""],
      [
        "123456",
        "Alice",
        "@alice",
        "Desk",
        "",
        "Yes",
        "0.38",
        "Operator",
        "A",
        "Unknown",
        "",
      ],
    ]);
  });

  test("protects the tabular structure and escapes spreadsheet formulas", () => {
    const { volunteers, displayedDays } = getAttendanceView(
      [
        makeItem({
          user_name: "=A1\n\tSmith",
          position_name: "+1",
          day_name: "@Day",
        }),
      ],
      {},
    );
    const text = attendanceTsv(volunteers, displayedDays, (key) => key);
    expect(text.split("\n")).toHaveLength(2);
    expect(text).toContain("'=A1 Smith");
    expect(text).toContain("'+1");
    expect(text).toContain("'@Day · Position");
  });
});
