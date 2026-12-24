import type {
  Attendance,
  VolunteersApiV1AttendanceSchemasAttendanceItem as AttendanceItem,
} from "@/client/types.gen";
import { averageAssessment } from "@/utils/assessment";

export type { AttendanceItem };
export type AttendanceDay = Pick<AttendanceItem, "day_id" | "day_name">;
export type AttendanceSearch = {
  day?: number;
  positions?: number[];
  halls?: (number | "none")[];
  statuses?: Attendance[];
};

export function getAttendanceLabel(
  attendance: Attendance,
  t: (key: string) => string,
): string {
  switch (attendance) {
    case "yes":
      return t("Yes");
    case "no":
      return t("No");
    case "late":
      return t("Late");
    case "sick":
      return t("Sick");
    case "confirmed":
      return t("Confirmed");
    default:
      return t("Unknown");
  }
}

// Confirmed is set by the volunteer before the day, the others by managers on the day
export const ATTENDANCE_OPTIONS: Attendance[] = [
  "yes",
  "no",
  "late",
  "sick",
  "unknown",
  "confirmed",
];

const ATTENDANCE_SORT_RANK: Record<Attendance, number> = {
  yes: 0,
  confirmed: 1,
  late: 2,
  sick: 3,
  no: 4,
  unknown: 5,
};

export function getAttendanceSortRank(
  attendance: Attendance | undefined,
): number {
  return attendance === undefined ? 6 : ATTENDANCE_SORT_RANK[attendance];
}

const isId = (value: unknown): value is number =>
  typeof value === "number" && Number.isSafeInteger(value) && value > 0;

export function parseAttendanceSearch(
  search: Record<string, unknown>,
): AttendanceSearch {
  const result: AttendanceSearch = {};
  if (isId(search.day)) result.day = search.day;
  if (Array.isArray(search.positions)) {
    const positions = search.positions.filter(isId);
    if (positions.length) result.positions = positions;
  }
  if (Array.isArray(search.halls)) {
    const halls = search.halls.filter(
      (id): id is number | "none" => isId(id) || id === "none",
    );
    if (halls.length) result.halls = halls;
  }
  const statuses = ATTENDANCE_OPTIONS.filter(
    (status) =>
      Array.isArray(search.statuses) && search.statuses.includes(status),
  );
  if (statuses.length) result.statuses = statuses;
  return result;
}

export type AttendanceRole = Pick<
  AttendanceItem,
  "position_name" | "hall_name"
> & {
  byDay: Map<number, AttendanceItem>;
};

export type VolunteerAttendance = {
  first: AttendanceItem;
  byDay: Map<number, AttendanceItem>;
  roles: Map<string, AttendanceRole>;
};

export function getAttendanceView(
  items: AttendanceItem[],
  filters: AttendanceSearch,
) {
  const days = new Map<number, AttendanceDay>();
  const visibleDays = new Set<number>();
  const people = new Map<number, AttendanceItem[]>();
  for (const item of items) {
    days.set(item.day_id, { day_id: item.day_id, day_name: item.day_name });
    if (
      (filters.day !== undefined && filters.day !== item.day_id) ||
      (filters.positions?.length &&
        !filters.positions.includes(item.position_id)) ||
      (filters.halls?.length &&
        !filters.halls.includes(item.hall_id ?? "none")) ||
      (filters.statuses?.length && !filters.statuses.includes(item.attendance))
    ) {
      continue;
    }
    visibleDays.add(item.day_id);
    const assignments = people.get(item.user_id) ?? [];
    assignments.push(item);
    people.set(item.user_id, assignments);
  }

  const volunteers = Array.from(people.values(), (assignments) => {
    // The API orders assignments by creation time. Use day order for roles and sorting.
    assignments.sort((a, b) => a.day_id - b.day_id);
    const roles = new Map<string, AttendanceRole>();
    const byDay = new Map<number, AttendanceItem>();
    for (const item of assignments) {
      const key = `${item.position_id}-${item.hall_id}`;
      let role = roles.get(key);
      if (!role) {
        role = {
          position_name: item.position_name,
          hall_name: item.hall_name,
          byDay: new Map(),
        };
        roles.set(key, role);
      }
      role.byDay.set(item.day_id, item);
      byDay.set(item.day_id, item);
    }
    return { first: assignments[0], roles, byDay };
  });
  const allDays = Array.from(days.values()).sort((a, b) => a.day_id - b.day_id);
  return {
    volunteers,
    days: allDays,
    displayedDays: allDays.filter((day) => visibleDays.has(day.day_id)),
  };
}

// Keep cells on one line and prevent spreadsheet applications from evaluating user input.
function textCell(value: string) {
  const text = value.replace(/[\t\r\n]+/g, " ");
  return /^\s*[=+@-]/.test(text) ? `'${text}` : text;
}

export function attendanceTsv(
  volunteers: VolunteerAttendance[],
  days: AttendanceDay[],
  t: (key: string) => string,
) {
  const headers = [
    t("ISU ID"),
    t("Name"),
    t("Telegram"),
    ...days.flatMap((day) =>
      [t("Position"), t("Hall"), t("Status"), t("Assessment")].map((label) =>
        textCell(`${day.day_name} · ${label}`),
      ),
    ),
  ];
  const rows = volunteers.map(({ first, byDay }) => [
    first.isu_id ?? "",
    textCell(first.user_name),
    first.user_telegram && /^\w+$/.test(first.user_telegram)
      ? `@${first.user_telegram}`
      : textCell(first.user_telegram ?? ""),
    ...days.flatMap((day) => {
      const item = byDay.get(day.day_id);
      if (!item) return ["", "", "", ""];
      return [
        textCell(item.position_name),
        textCell(item.hall_name ?? ""),
        getAttendanceLabel(item.attendance, t),
        averageAssessment(item.assessments) ?? "",
      ];
    }),
  ]);
  return [headers, ...rows].map((row) => row.join("\t")).join("\n");
}
