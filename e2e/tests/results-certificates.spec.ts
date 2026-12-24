import { readFile } from "node:fs/promises";
import {
  attendanceRow,
  copyAttendance,
  dayCell,
  markAttendance,
  selectAttendanceFilter,
  unzipText,
} from "../support/results-certificates";
import { expect, test } from "../support/fixtures";
import { RUN_TAG, users, VOLUNTEERS } from "../support/users";

// The admin and hall manager mark attendance. The admin then assesses a volunteer,
// exports attendance, checks the results, generates certificates and exports the year.
test("attendance -> assessment -> results -> certificates -> export", async ({
  adminPage: page,
  adminApi,
  apiAs,
  pageAs,
}, testInfo) => {
  test.setTimeout(120_000);

  // --- Preconditions via API ---
  const yearName = `E2E Results ${RUN_TAG}`;
  const yearId = await adminApi.createYear(yearName);
  await adminApi.editYear(yearId, { open_for_registration: true });

  const usherName = `Hall usher ${RUN_TAG}`;
  const deskName = `Info desk ${RUN_TAG}`;
  const hallName = `Main hall ${RUN_TAG}`;
  const hallPosition = await adminApi.createPosition({
    year_id: yearId,
    name: usherName,
    has_halls: true,
  });
  const deskPosition = await adminApi.createPosition({
    year_id: yearId,
    name: deskName,
  });
  const managerPosition = await adminApi.createPosition({
    year_id: yearId,
    name: `Hall manager ${RUN_TAG}`,
    has_halls: true,
    is_manager: true,
  });
  const hallId = await adminApi.createHall({
    year_id: yearId,
    name: hallName,
  });

  const partyHallName = `Party hall ${RUN_TAG}`;
  const partyHallId = await adminApi.createHall({
    year_id: yearId,
    name: partyHallName,
  });
  const days = [
    { name: `Day 1 ${RUN_TAG}`, mandatory: true },
    { name: `Day 2 ${RUN_TAG}`, mandatory: true },
    { name: `Party ${RUN_TAG}`, mandatory: false },
  ];
  const dayIds: number[] = [];
  for (const day of days) {
    dayIds.push(
      await adminApi.createDay({
        year_id: yearId,
        name: day.name,
        mandatory: day.mandatory,
        assignment_published: true,
      }),
    );
  }
  const [day1, day2, party] = days.map((d) => d.name);

  const [first, second, last] = dayIds;
  const desk = { position_id: deskPosition, hall_id: null };
  const placement = {
    // Create the desk assignment first to check that day order determines the first role.
    vol1: [
      { day_id: second, ...desk },
      { day_id: first, position_id: hallPosition, hall_id: hallId },
      { day_id: last, position_id: hallPosition, hall_id: partyHallId },
    ],
    vol2: [
      { day_id: first, position_id: managerPosition, hall_id: hallId },
      { day_id: second, ...desk },
    ],
    vol3: dayIds.map((day_id) => ({ day_id, ...desk })),
  };
  type Vol = keyof typeof placement;
  const names = {} as Record<Vol, { first: string; last: string }>;
  for (const key of VOLUNTEERS as Vol[]) {
    names[key] = { first: users[key].firstNameEn, last: users[key].lastNameEn };
    const api = await apiAs(key);
    const me = await api.get<{ user_id: number; last_name_en: string }>(
      "/auth/me",
    );
    expect(me.last_name_en).toBe(users[key].lastNameEn);

    await api.apply(yearId, {
      desired_positions_ids: [deskPosition],
      itmo_group: "M3100",
    });
    const formId = await adminApi.formIdOf(yearId, me.user_id);
    for (const assignment of placement[key]) {
      await adminApi.assign({ application_form_id: formId, ...assignment });
    }
  }

  // Names as the attendance page shows them: "<first en> <last en>"
  const nameOf = (key: Vol) => `${names[key].first} ${names[key].last}`;
  const [alice, boris, vera] = [nameOf("vol1"), nameOf("vol2"), nameOf("vol3")];

  // --- 1. Attendance through the UI ---
  const attendancePath = `/${yearId}/attendance`;
  const group = attendanceRow(page, alice);
  const tab = (name: string) => page.getByRole("tab", { name, exact: true });

  await test.step("admin marks attendance on a narrow screen", async () => {
    const desktopViewport = page.viewportSize()!;
    const session = await page.context().newCDPSession(page);
    await page.setViewportSize({ width: 320, height: 740 });
    try {
      await page.goto(`${attendancePath}?day=${first}`);
      const main = page.getByRole("main");
      const sortBy = main.getByRole("combobox", { name: /^Sort by/ });
      const sortLabel = main.locator("label").filter({ hasText: /^Sort by$/ });
      await expect
        .poll(async () => {
          const field = await sortBy.boundingBox();
          const label = await sortLabel.boundingBox();
          return (
            !!field &&
            !!label &&
            label.y + label.height < field.y + field.height / 2
          );
        })
        .toBe(true);
      const daySelect = main.getByRole("combobox", { name: /^Day(?: |$)/ });
      await expect(daySelect).toHaveText(day1);

      const volunteer = main.getByRole("listitem").filter({ hasText: alice });
      await expect(volunteer.getByText(usherName)).toBeVisible();
      await expect(volunteer.getByText(hallName)).toBeVisible();

      const status = volunteer.getByRole("button", {
        name: "Unknown",
        exact: true,
      });
      const assessment = volunteer.getByRole("button", {
        name: "Add assessment",
      });
      for (const control of [status, assessment]) {
        await expect(control).toBeVisible();
        const bounds = await control.boundingBox();
        if (!bounds) throw new Error("Expected an on-screen control");
        expect(bounds.x).toBeGreaterThanOrEqual(0);
        expect(bounds.x + bounds.width).toBeLessThanOrEqual(320);
        expect(bounds.height).toBeGreaterThanOrEqual(44);
      }
      await main.getByRole("combobox", { name: /^Attendance/ }).click();
      await page.getByRole("option", { name: "Late", exact: true }).click();
      await status.click();
      await expect(
        volunteer.getByRole("button", { name: "Late", exact: true }),
      ).toBeVisible();
      await assessment.click();
      const dialog = page.getByRole("dialog", { name: "Add Assessment" });
      await dialog.getByLabel("Comment").fill("Mobile assessment");
      await page.setViewportSize({ width: 932, height: 430 });
      await expect(dialog.getByLabel("Comment")).toHaveValue(
        "Mobile assessment",
      );
      await dialog.getByRole("button", { name: "Cancel" }).click();
      await page.setViewportSize({ width: 320, height: 740 });
      await expect(dialog).toBeHidden();

      await daySelect.click();
      await page.getByRole("option", { name: "All Days", exact: true }).click();
      await expect(page).not.toHaveURL(/\?day=/);
      for (const day of [day1, day2, party]) {
        await expect(volunteer.getByText(day, { exact: true })).toBeVisible();
      }

      // With browser controls visible, only the volunteer list should scroll.
      await session.send("Emulation.setSmallViewportHeightDifferenceOverride", {
        difference: 76,
      });
      const lastAction = main.getByRole("list").getByRole("button").last();
      await lastAction.scrollIntoViewIfNeeded();
      await expect(lastAction).toBeInViewport({ ratio: 1 });
      await expect(daySelect).toBeInViewport({ ratio: 1 });
      expect(
        await page.evaluate(() => {
          const root = document.documentElement;
          return root.scrollHeight - root.clientHeight;
        }),
      ).toBe(0);

      const names = main
        .getByRole("listitem")
        .getByRole("heading", { level: 2 });
      const originalOrder = await names.allTextContents();
      await sortBy.click();
      await page.getByRole("option", { name: day1, exact: true }).click();
      await expect(names.first()).toHaveText(alice);
      await main.getByRole("button", { name: "Sort descending" }).click();
      await expect(names.last()).toHaveText(alice);
      if (originalOrder.at(-1) === alice) {
        await main.getByRole("button", { name: "Sort ascending" }).click();
        await expect(names.first()).toHaveText(alice);
      }

      await daySelect.click();
      await page.getByRole("option", { name: day2, exact: true }).click();
      await expect(page).toHaveURL(new RegExp(`day=${second}$`));
      await expect(sortBy).toHaveText("Unsorted");
      await expect(names).toHaveText(originalOrder);

      await daySelect.click();
      await page.getByRole("option", { name: "All Days", exact: true }).click();
      const roles = volunteer.getByRole("heading", { level: 3 });
      await expect(roles).toHaveCount(3);
      await main.getByRole("button", { name: "Filters" }).click();
      await selectAttendanceFilter(page, "Filter by hall", "No Hall");
      await page
        .getByRole("dialog")
        .getByRole("button", { name: "Close" })
        .click();
      await expect(
        main.getByRole("button", { name: "Filters (1)" }),
      ).toBeVisible();
      await expect(roles).toHaveText(deskName);
      await expect(volunteer.getByText(day2)).toBeVisible();
      await expect(volunteer.getByText(day1)).toHaveCount(0);
    } finally {
      await session.detach();
      await page.setViewportSize(desktopViewport);
    }
  });

  await test.step("the hall manager marks attendance without access to exports or ISU", async () => {
    const manager = await pageAs("vol2");
    const response = manager.waitForResponse((r) =>
      r.url().endsWith(`/attendance/${yearId}/all`),
    );
    await manager.goto(attendancePath);
    const { attendance } = await (await response).json();
    expect(attendance).toHaveLength(2);
    for (const item of attendance) expect(item.isu_id).toBeNull();
    await expect(
      attendanceRow(manager, alice).getByRole("button", { name: "Late" }),
    ).toBeVisible();
    await expect(
      manager.getByRole("button", {
        name: /Copy data|Download data|Add assessment/,
      }),
    ).toHaveCount(0);
    await markAttendance(manager, boris, day1, "Late");
  });

  const plan: [string, string, "Yes" | "No"][] = [
    [alice, day2, "Yes"],
    [alice, party, "Yes"],
    [vera, day1, "No"],
    [vera, day2, "No"],
    [vera, party, "No"],
  ];

  await test.step("admin marks attendance", async () => {
    await page.goto(attendancePath);
    await expect(group.getByRole("rowheader")).toHaveCount(1);
    await expect(group.getByRole("row")).toHaveCount(3);
    await expect(group.getByRole("row").first()).toContainText(hallName);
    await expect(await dayCell(page, group, day2)).toContainText("Unknown");
    await tab(party).click();
    await expect(group.getByRole("row")).toHaveCount(1);
    await expect(group).toContainText(partyHallName);
    await expect(attendanceRow(page, boris)).toHaveCount(0);
    await tab("All Days").click();
    for (const [name, day, label] of plan) {
      await markAttendance(page, name, day, label);
    }
  });

  await test.step("attendance persists after reload", async () => {
    await page.reload();
    for (const name of [alice, boris]) {
      await expect(
        await dayCell(page, attendanceRow(page, name), day1),
      ).toContainText("Late");
    }
    for (const [name, day, label] of plan) {
      const cell = await dayCell(page, attendanceRow(page, name), day);
      await expect(cell.getByText(label, { exact: true })).toBeVisible();
    }
    // Untouched: Boris on day 2 stays unknown
    const untouched = await dayCell(page, attendanceRow(page, boris), day2);
    await expect(untouched.getByText("Unknown", { exact: true })).toBeVisible();
  });

  // --- 2. Assessment through the UI ---
  const comment = `Great job at the hall ${RUN_TAG}`;
  await test.step("admin adds an assessment", async () => {
    const cell = await dayCell(page, group, day1);
    await cell.getByRole("button", { name: "Add assessment" }).click();

    const dialog = page.getByRole("dialog", { name: "Add Assessment" });
    await dialog.getByRole("button", { name: "0.5", exact: true }).click();
    await expect(dialog.getByLabel("Score")).toHaveValue("0.5");
    await dialog.getByLabel("Comment").fill(comment);
    await dialog.getByRole("button", { name: "Save" }).click();
    await expect(dialog).toBeHidden();

    // The cell now shows the score; the comment is the tooltip of it
    await expect(cell.getByLabel(comment)).toContainText("0.5");
    await page.reload();
    const reloaded = await dayCell(page, group, day1);
    await expect(reloaded.getByLabel(comment)).toContainText("0.5");
  });

  await test.step("the attendance export follows the sorted volunteer groups", async () => {
    await page.getByRole("columnheader", { name: "Position" }).click();
    const order = [boris, alice, vera];
    await expect(page.getByRole("rowheader")).toContainText(order);
    await expect(group.getByRole("row")).toHaveCount(3);
    const copied = await copyAttendance(page);
    const rows = copied
      .split("\n")
      .slice(1)
      .map((row) => row.split("\t"));
    expect(rows.map((row) => row[1])).toEqual(order);
    expect([rows[1][3], rows[1][7], rows[1][11]]).toEqual([
      usherName,
      deskName,
      usherName,
    ]);
  });

  await test.step("export a filtered assessment and correct the attendance", async () => {
    await selectAttendanceFilter(page, "Filter by position", usherName);
    await selectAttendanceFilter(page, "Filter by hall", hallName);
    await selectAttendanceFilter(page, "Filter by status", "Late");
    const empty = page.getByText("No volunteers match the filters");
    await tab(day2).click();
    await expect(empty).toBeVisible();
    await tab("All Days").click();
    await page.reload();
    await expect(group.getByRole("row")).toHaveCount(1);
    await expect(group).toContainText(hallName);
    for (const name of [day2, party]) {
      await expect(page.getByRole("columnheader", { name })).toHaveCount(0);
    }
    const copied = await copyAttendance(page);
    const downloadButton = page.getByRole("button", { name: "Download data" });
    const downloadPromise = page.waitForEvent("download");
    await downloadButton.click();
    const download = await downloadPromise;
    expect(await readFile(await download.path(), "utf8")).toBe(copied);
    expect(copied.split("\n").slice(1)).toEqual([
      [
        users.vol1.isuId,
        alice,
        `@${users.vol1.username.replaceAll("-", "_")}`,
        usherName,
        hallName,
        "Late",
        "0.5",
      ].join("\t"),
    ]);

    // Mark Alice present. Her assignment leaves the active Late filter.
    await group.getByRole("button", { name: "Late" }).click();
    await expect(empty).toBeVisible();
    await expect(downloadButton).toBeDisabled();
    await page.getByRole("button", { name: "Reset filters" }).click();
    await expect(group.getByRole("row")).toHaveCount(3);
    await expect(await dayCell(page, group, day1)).toContainText("Yes");
  });

  // --- 3. Results page ---
  await test.step("results show experience of the volunteers", async () => {
    await page.goto(`/${yearId}/results`);
    await expect(page.getByRole("heading", { name: "Results" })).toBeVisible();
    const resultRow = (key: Vol) =>
      page.getByRole("row").filter({ hasText: names[key].last });
    for (const key of ["vol1", "vol2"] as const) {
      const row = resultRow(key);
      await expect(row).toHaveCount(1);
      // Experience and total assessment columns hold numbers
      await expect(row.getByRole("cell").nth(1)).toHaveText(/\d+\.\d\d/);
      await expect(row.getByRole("cell").nth(3)).toHaveText(/\d+\.\d\d/);
    }
    // Results list only volunteers who came (yes/late) at least once,
    // see YearService.get_year_results
    await expect(resultRow("vol3")).toHaveCount(0);

    // The assessment added above is listed for Alice
    const aliceRow = page.getByRole("row").filter({ hasText: names.vol1.last });
    await expect(aliceRow.getByText("(1 assessments)")).toBeVisible();
    await aliceRow.getByRole("cell").nth(5).getByRole("button").click();
    const popover = page.getByRole("presentation").filter({ hasText: comment });
    await expect(popover.getByText(comment)).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(popover).toBeHidden();
  });

  // --- 4. Certificates ---
  await test.step("certificates are generated", async () => {
    const popupPromise = page.waitForEvent("popup");
    await page.getByRole("button", { name: "Generate Certificates" }).click();
    const popup = await popupPromise;
    await popup.waitForLoadState();

    await expect(popup).toHaveTitle(`Volunteer Certificates - ${yearName}`);
    const holders = popup.locator(".certificate-name");
    // Only volunteers with yes/late on a mandatory day: Alice and Boris
    await expect(holders).toHaveCount(2);
    for (const key of ["vol1", "vol2"] as const) {
      const certificate = holders.filter({ hasText: names[key].last });
      await expect(certificate).toHaveCount(1);
      await expect(certificate).toContainText(names[key].first);
    }
    await expect(holders.filter({ hasText: names.vol3.last })).toHaveCount(0);
    await expect(popup.locator(".certificate-year").first()).toHaveText(
      yearName,
    );

    const html = await popup.content();
    expect(html).toContain(yearName);
    expect(html).not.toContain(names.vol3.last);
    const backgrounds = popup.getByRole("img", {
      name: "Certificate Background",
    });
    await expect(backgrounds).toHaveCount(2);
    await expect(backgrounds.first()).toHaveAttribute(
      "src",
      /^data:image\/svg\+xml;base64,.{100,}/,
    );

    await testInfo.attach("certificates.png", {
      body: await popup.screenshot({ fullPage: true }),
      contentType: "image/png",
    });
    await testInfo.attach("certificates.html", {
      body: html,
      contentType: "text/html",
    });
    await popup.close();
  });

  // --- 5. Export ---
  await test.step("year export downloads CSVs with the volunteers", async () => {
    await page.goto(`/${yearId}/settings`);
    const downloadPromise = page.waitForEvent("download");
    await page.getByRole("button", { name: "Export to ZIP" }).click();
    const download = await downloadPromise;
    expect(download.suggestedFilename()).toMatch(/\.zip$/);

    const zip = await readFile(await download.path());
    expect(zip.length).toBeGreaterThan(0);
    const files = unzipText(zip);
    const usersCsv = [...files.entries()].find(([name]) =>
      name.includes("users"),
    )?.[1];
    expect(usersCsv, `users CSV in ${[...files.keys()]}`).toBeTruthy();
    for (const key of VOLUNTEERS as Vol[]) {
      expect(usersCsv).toContain(names[key].last);
      expect(usersCsv).toContain(names[key].first);
    }
    await testInfo.attach("users.csv", {
      body: usersCsv ?? "",
      contentType: "text/csv",
    });
  });
});
