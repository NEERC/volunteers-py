import { readFile } from "node:fs/promises";
import { expect, test } from "../support/fixtures";
import { attendanceRow, dayCell } from "../support/results-certificates";
import { RUN_TAG, users } from "../support/users";

test("attendance groups roles, filters assignments and limits export to admins", async ({
  adminPage: page,
  adminApi,
  apiAs,
  pageAs,
}) => {
  const yearId = await adminApi.createYear(`Attendance ${RUN_TAG}`);
  await adminApi.editYear(yearId, { open_for_registration: true });
  const createDay = (name: string) =>
    adminApi.createDay({ year_id: yearId, name });
  const friday = await createDay("Friday");
  const saturday = await createDay("Saturday");
  const sunday = await createDay("Sunday");
  const hall = await adminApi.createHall({ year_id: yearId, name: "North" });
  const otherHall = await adminApi.createHall({
    year_id: yearId,
    name: "South",
  });
  const usher = await adminApi.createPosition({
    year_id: yearId,
    name: "Usher",
    has_halls: true,
  });
  const desk = await adminApi.createPosition({ year_id: yearId, name: "Desk" });
  const manager = await adminApi.createPosition({
    year_id: yearId,
    name: "Manager",
    has_halls: true,
    is_manager: true,
  });
  async function register(key: "vol1" | "vol2") {
    const api = await apiAs(key);
    await api.apply(yearId, { desired_positions_ids: [usher] });
    return adminApi.formIdOf(yearId, (await api.me()).user_id);
  }
  const alice = await register("vol1");
  const boris = await register("vol2");
  const aliceName = `${users.vol1.firstNameEn} ${users.vol1.lastNameEn}`;
  const borisName = `${users.vol2.firstNameEn} ${users.vol2.lastNameEn}`;
  await adminApi.assign({
    application_form_id: alice,
    day_id: saturday,
    position_id: desk,
  });
  const first = await adminApi.assign({
    application_form_id: alice,
    day_id: friday,
    position_id: usher,
    hall_id: hall,
  });
  await adminApi.assign({
    application_form_id: alice,
    day_id: sunday,
    position_id: usher,
    hall_id: otherHall,
  });
  await adminApi.assign({
    application_form_id: boris,
    day_id: friday,
    position_id: manager,
    hall_id: hall,
  });
  await adminApi.setAttendance(first, "late");
  await adminApi.addAssessment({
    user_day_id: first,
    value: 0.5,
    comment: "Helpful",
  });

  // Exercise the copy action without touching the system clipboard.
  await page.addInitScript(() => {
    let text = "";
    Object.defineProperty(navigator, "clipboard", {
      value: {
        writeText: async (value: string) => {
          text = value;
        },
        readText: async () => text,
      },
    });
  });
  const path = `/${yearId}/attendance`;
  await page.goto(path);
  const group = attendanceRow(page, aliceName);
  const tab = (name: string) => page.getByRole("tab", { name, exact: true });
  const select = async (label: string, value: string) => {
    await page.getByRole("combobox", { name: label }).click();
    await page.getByRole("option", { name: value, exact: true }).click();
    await page.keyboard.press("Escape");
  };

  await test.step("day keeps only the assigned people and roles", async () => {
    await expect(group.getByRole("rowheader")).toHaveCount(1);
    await expect(group.getByRole("row")).toHaveCount(3);
    await expect(group.getByRole("row").first()).toContainText("North");
    await expect(await dayCell(page, group, "Saturday")).toContainText(
      "Unknown",
    );
    await tab("Saturday").click();
    await expect(group.getByRole("row")).toHaveCount(1);
    await expect(group).toContainText("Desk");
    await expect(attendanceRow(page, borisName)).toHaveCount(0);
    await tab("All Days").click();
  });

  await test.step("sorting moves a person with all roles and sets the export order", async () => {
    // Alice's Desk assignment was created first, but Usher is first by day.
    await page.getByRole("columnheader", { name: "Position" }).click();
    const names = page.getByRole("rowheader");
    await expect(names).toContainText([borisName, aliceName]);
    await expect(group.getByRole("row")).toHaveCount(3);
    await page.getByRole("button", { name: "Copy data" }).click();
    const copied = await page.evaluate(() => navigator.clipboard.readText());
    const rows = copied
      .split("\n")
      .slice(1)
      .map((row) => row.split("\t"));
    expect(rows.map((row) => row[1])).toEqual([borisName, aliceName]);
    expect([rows[1][3], rows[1][7], rows[1][11]]).toEqual([
      "Usher",
      "Desk",
      "Usher",
    ]);
  });

  await test.step("combined filters survive navigation and only matching cells are exported", async () => {
    await select("Filter by position", "Usher");
    await select("Filter by hall", "North");
    await select("Filter by status", "Late");
    await tab("Saturday").click();
    await expect(
      page.getByText("No volunteers match the filters"),
    ).toBeVisible();
    await tab("All Days").click();
    await page.reload();
    await expect(group.getByRole("row")).toHaveCount(1);
    await expect(group).toContainText("North");
    await expect(
      page.getByRole("columnheader", { name: "Saturday" }),
    ).toHaveCount(0);
    await expect(
      page.getByRole("columnheader", { name: "Sunday" }),
    ).toHaveCount(0);
    await page.getByRole("button", { name: "Copy data" }).click();
    const copied = await page.evaluate(() => navigator.clipboard.readText());
    const [download] = await Promise.all([
      page.waitForEvent("download"),
      page.getByRole("button", { name: "Download data" }).click(),
    ]);
    expect(await readFile(await download.path(), "utf8")).toBe(copied);
    expect(copied.split("\n")).toHaveLength(2);
    expect(copied.split("\n")[1].split("\t")).toEqual([
      String(users.vol1.isuId),
      aliceName,
      `@${users.vol1.username.replaceAll("-", "_")}`,
      "Usher",
      "North",
      "Late",
      "0.5",
    ]);
    await group.getByRole("button", { name: "Late" }).click();
    await expect(
      page.getByText("No volunteers match the filters"),
    ).toBeVisible();
    await expect(
      page.getByRole("button", { name: "Download data" }),
    ).toBeDisabled();
    await page.getByRole("button", { name: "Reset filters" }).click();
    await expect(group.getByRole("row")).toHaveCount(3);
  });

  await test.step("mobile cards show only matching role sections", async () => {
    await page.setViewportSize({ width: 320, height: 740 });
    const card = page
      .getByRole("main")
      .getByRole("listitem")
      .filter({ hasText: aliceName });
    await expect(card.getByRole("heading", { level: 3 })).toHaveCount(3);
    await page.getByRole("button", { name: "Filters" }).click();
    await select("Filter by hall", "No Hall");
    await page
      .getByRole("dialog")
      .getByRole("button", { name: "Close" })
      .click();
    await expect(
      page.getByRole("button", { name: "Filters (1)" }),
    ).toBeVisible();
    await expect(card.getByRole("heading", { level: 3 })).toHaveText("Desk");
    await expect(card.getByText("Saturday")).toBeVisible();
    await expect(card.getByText("Friday")).toHaveCount(0);
  });

  await test.step("manager can mark attendance but cannot export or see ISU", async () => {
    const managerPage = await pageAs("vol2");
    const response = managerPage.waitForResponse((r) =>
      r.url().endsWith(`/attendance/${yearId}/all`),
    );
    await managerPage.goto(path);
    const data = await (await response).json();
    expect(data.attendance).toHaveLength(2);
    for (const item of data.attendance) expect(item.isu_id).toBeNull();
    await expect(
      attendanceRow(managerPage, aliceName).getByRole("button", {
        name: "Yes",
      }),
    ).toBeVisible();
    await expect(
      managerPage.getByRole("button", { name: /Copy data|Download data/ }),
    ).toHaveCount(0);
    await expect(
      managerPage.getByRole("button", { name: "Add assessment" }),
    ).toHaveCount(0);
    const row = attendanceRow(managerPage, borisName);
    await row.getByRole("button", { name: "Unknown" }).click();
    await expect(row.getByRole("button", { name: "Yes" })).toBeVisible();
  });
});
