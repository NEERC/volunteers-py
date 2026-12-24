import { ArrowDownward, ArrowUpward } from "@mui/icons-material";
import {
  Alert,
  Box,
  ButtonBase,
  IconButton,
  MenuItem,
  Paper,
  Tab,
  Table,
  TableBody,
  TableCell,
  TableContainer,
  TableHead,
  TableRow,
  Tabs,
  TextField,
  Tooltip,
  Typography,
  useMediaQuery,
  useTheme,
} from "@mui/material";
import {
  createFileRoute,
  useNavigate,
  useSearch,
} from "@tanstack/react-router";
import {
  type ColumnDef,
  flexRender,
  getCoreRowModel,
  getSortedRowModel,
  type SortingState,
  useReactTable,
} from "@tanstack/react-table";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import type { Attendance } from "@/client/types.gen";
import { AssessmentInput } from "@/components/AssessmentInput";
import { AttendanceExport } from "@/components/AttendanceExport";
import { AttendanceFilters } from "@/components/AttendanceFilters";
import {
  AttendanceSelector,
  getAttendanceIcon,
} from "@/components/AttendanceSelector";
import {
  useAddAssessment,
  useAttendance,
  useDeleteAssessment,
  useEditAssessment,
  useSaveAttendance,
} from "@/data/use-year";
import {
  type AttendanceDay,
  type AttendanceItem,
  type AttendanceSearch,
  getAttendanceLabel,
  getAttendanceSortRank,
  getAttendanceView,
  parseAttendanceSearch,
  type VolunteerAttendance,
} from "@/utils/attendance";
import { shouldBeManager } from "@/utils/should-be-logged-in";

export const Route = createFileRoute("/_logged-in/$yearId/attendance")({
  component: RouteComponent,
  validateSearch: parseAttendanceSearch,
  beforeLoad: async ({ context, params }) => {
    await shouldBeManager(context, params.yearId);
    return {
      title: "Attendance",
    };
  },
});

const UNSORTED = "unsorted";

function RouteComponent() {
  const { t } = useTranslation();
  const theme = useTheme();
  const isMobile = useMediaQuery(theme.breakpoints.down("lg"));
  const { yearId } = Route.useParams();
  const { user } = Route.useRouteContext();
  const navigate = useNavigate();
  const search = useSearch({ from: "/_logged-in/$yearId/attendance" });
  const [selectedAttendance, setSelectedAttendance] =
    useState<Attendance>("yes");

  const { data: attendanceData, isLoading: attendanceLoading } =
    useAttendance(yearId);
  const saveAttendanceMutation = useSaveAttendance();
  const addAssessmentMutation = useAddAssessment();
  const editAssessmentMutation = useEditAssessment();
  const deleteAssessmentMutation = useDeleteAssessment();

  const isAdmin = user?.is_admin === true;
  const items = attendanceData?.attendance;
  const { days, displayedDays, volunteers } = useMemo(
    () => getAttendanceView(items ?? [], search),
    [items, search],
  );
  const selectedDayId = search.day;

  const columns = useMemo<ColumnDef<VolunteerAttendance>[]>(
    () => [
      {
        id: "user_name",
        accessorFn: (v) => v.first.user_name,
        header: t("Name"),
      },
      {
        id: "position_name",
        accessorFn: (v) => v.first.position_name,
        header: t("Position"),
      },
      {
        id: "hall_name",
        accessorFn: (volunteer) => volunteer.first.hall_name ?? "",
        header: t("Hall"),
      },
      ...displayedDays.map((day) => ({
        id: `day-${day.day_id}`,
        accessorFn: (volunteer: VolunteerAttendance) =>
          getAttendanceSortRank(volunteer.byDay.get(day.day_id)?.attendance),
        header: day.day_name,
      })),
    ],
    [t, displayedDays],
  );

  const [sorting, setSorting] = useState<SortingState>([]);

  const visibleSorting = useMemo(
    () =>
      sorting.filter(({ id }) => columns.some((column) => id === column.id)),
    [columns, sorting],
  );

  const table = useReactTable({
    data: volunteers,
    getRowId: (volunteer) => String(volunteer.first.user_id),
    columns,
    state: { sorting: visibleSorting },
    onSortingChange: (updater) =>
      setSorting(
        typeof updater === "function" ? updater(visibleSorting) : updater,
      ),
    getCoreRowModel: getCoreRowModel(),
    getSortedRowModel: getSortedRowModel(),
  });

  const changeFilters = (next: AttendanceSearch) => {
    navigate({
      to: "/$yearId/attendance",
      params: { yearId },
      search: next,
    });
  };
  const changeDay = (day: number | "all") =>
    changeFilters({ ...search, day: day === "all" ? undefined : day });

  const handleAttendanceChange = async (
    userDayId: number,
    attendance: Attendance,
  ) => {
    await saveAttendanceMutation.mutateAsync({
      user_day_id: userDayId,
      attendance,
    });
  };

  const handleAddAssessment = async (
    userDayId: number,
    value: number,
    comment: string,
  ) => {
    await addAssessmentMutation.mutateAsync({
      user_day_id: userDayId,
      value,
      comment,
    });
  };

  const handleEditAssessment = async (
    assessmentId: number,
    value: number | null,
    comment: string | null,
  ) => {
    await editAssessmentMutation.mutateAsync({
      assessment_id: assessmentId,
      value,
      comment,
    });
  };

  const handleDeleteAssessment = async (assessmentId: number) => {
    await deleteAssessmentMutation.mutateAsync(assessmentId);
  };

  if (attendanceLoading) {
    return (
      <Box sx={{ p: 3 }}>
        <Typography>{t("Loading...")}</Typography>
      </Box>
    );
  }

  if (!attendanceData)
    return <Alert severity="error">{t("Failed to load data")}</Alert>;

  const headers = table.getFlatHeaders();
  const activeSort = visibleSorting[0];
  const sortDirectionLabel = activeSort?.desc
    ? t("Sort ascending")
    : t("Sort descending");
  const attendanceSelector = (
    <AttendanceSelector
      value={selectedAttendance}
      onChange={setSelectedAttendance}
      isMobile={isMobile}
    />
  );
  const sortedVolunteers = table.getRowModel().rows.map((row) => row.original);
  const filters = (
    <AttendanceFilters
      search={search}
      items={items ?? []}
      isMobile={isMobile}
      onChange={changeFilters}
    />
  );
  const exportActions = isAdmin && (
    <AttendanceExport
      yearId={yearId}
      volunteers={sortedVolunteers}
      days={displayedDays}
    />
  );
  const rows = sortedVolunteers.map((volunteer) => (
    <VolunteerRow
      key={volunteer.first.user_id}
      volunteer={volunteer}
      days={displayedDays}
      isMobile={isMobile}
      showDayNames={selectedDayId === undefined}
      canEditAssessment={isAdmin}
      onAttendanceChange={handleAttendanceChange}
      onAddAssessment={handleAddAssessment}
      onEditAssessment={handleEditAssessment}
      onDeleteAssessment={handleDeleteAssessment}
      selectedAttendance={selectedAttendance}
    />
  ));

  return (
    <Box
      sx={{
        width: "100%",
        flex: 1,
        minHeight: 0,
        display: "flex",
        flexDirection: "column",
        overflow: "hidden",
      }}
    >
      <Box
        sx={{
          borderBottom: 1,
          borderColor: "divider",
          px: { xs: 1.5, lg: 2 },
          py: 1,
        }}
      >
        {isMobile ? (
          <Box
            sx={{
              display: "grid",
              gridTemplateColumns: "minmax(0, 1fr)",
              "@media (min-width: 420px)": {
                gridTemplateColumns: "repeat(2, minmax(0, 1fr))",
              },
              gap: 1,
            }}
          >
            <TextField
              select
              size="small"
              label={t("Day")}
              value={selectedDayId ?? "all"}
              onChange={({ target: { value } }) =>
                changeDay(value === "all" ? value : Number(value))
              }
              slotProps={{ select: { autoWidth: true } }}
              sx={{ "& .MuiInputBase-root": { minHeight: 44 } }}
            >
              <MenuItem value="all">{t("All Days")}</MenuItem>
              {days.map((day) => (
                <MenuItem key={day.day_id} value={day.day_id}>
                  {day.day_name}
                </MenuItem>
              ))}
            </TextField>
            {attendanceSelector}
            <Box
              sx={{
                gridColumn: "1 / -1",
                display: "flex",
                gap: 1,
                alignItems: "center",
              }}
            >
              {filters}
              {exportActions}
            </Box>
            <Box sx={{ gridColumn: "1 / -1", display: "flex", gap: 0.5 }}>
              <TextField
                select
                fullWidth
                size="small"
                label={t("Sort by")}
                value={activeSort?.id ?? UNSORTED}
                onChange={({ target: { value } }) =>
                  setSorting(
                    value === UNSORTED ? [] : [{ id: value, desc: false }],
                  )
                }
                slotProps={{ select: { autoWidth: true } }}
                sx={{ minWidth: 0, "& .MuiInputBase-root": { minHeight: 44 } }}
              >
                <MenuItem value={UNSORTED}>{t("Unsorted")}</MenuItem>
                {headers.map((header) => (
                  <MenuItem key={header.id} value={header.column.id}>
                    {flexRender(
                      header.column.columnDef.header,
                      header.getContext(),
                    )}
                  </MenuItem>
                ))}
              </TextField>
              <Tooltip title={sortDirectionLabel}>
                <span>
                  <IconButton
                    aria-label={sortDirectionLabel}
                    disabled={!activeSort}
                    sx={{ width: 44, height: 44 }}
                    onClick={() => {
                      if (activeSort) {
                        setSorting([
                          { id: activeSort.id, desc: !activeSort.desc },
                        ]);
                      }
                    }}
                  >
                    {activeSort?.desc ? <ArrowDownward /> : <ArrowUpward />}
                  </IconButton>
                </span>
              </Tooltip>
            </Box>
          </Box>
        ) : (
          <>
            <Box
              sx={{
                display: "flex",
                alignItems: "center",
                gap: 1.5,
                flexWrap: "wrap",
                mb: 1.5,
              }}
            >
              <Typography variant="body2" fontWeight="medium">
                {t("Mark attendance")}
              </Typography>
              {attendanceSelector}
              {exportActions}
            </Box>
            {filters}
            <Tabs
              value={selectedDayId ?? "all"}
              onChange={(_, value) => changeDay(value as number | "all")}
              variant="scrollable"
              scrollButtons="auto"
            >
              <Tab label={t("All Days")} value="all" />
              {days.map((day) => (
                <Tab key={day.day_id} label={day.day_name} value={day.day_id} />
              ))}
            </Tabs>
          </>
        )}
      </Box>

      <Box
        sx={{ flex: 1, minHeight: 0, overflow: "auto", p: { xs: 1.5, lg: 2 } }}
      >
        {!rows.length ? (
          <Typography color="text.secondary" textAlign="center" sx={{ py: 4 }}>
            {t("No volunteers match the filters")}
          </Typography>
        ) : isMobile ? (
          <Box
            component="ul"
            role="list"
            sx={{ listStyle: "none", m: 0, p: 0, display: "grid", gap: 1 }}
          >
            {rows}
          </Box>
        ) : (
          <TableContainer component={Paper} sx={{ maxHeight: "100%" }}>
            <Table stickyHeader size="small">
              <TableHead>
                {table.getHeaderGroups().map((headerGroup) => (
                  <TableRow key={headerGroup.id}>
                    {headerGroup.headers.map((header) => (
                      <TableCell
                        key={header.id}
                        align={
                          header.column.id.startsWith("day-")
                            ? "center"
                            : "left"
                        }
                        onClick={header.column.getToggleSortingHandler()}
                        sx={{
                          cursor: header.column.getCanSort()
                            ? "pointer"
                            : "default",
                          userSelect: "none",
                          "&:hover": header.column.getCanSort()
                            ? { backgroundColor: "action.hover" }
                            : {},
                        }}
                      >
                        {flexRender(
                          header.column.columnDef.header,
                          header.getContext(),
                        )}
                        {header.column.getIsSorted() === "asc" && " ↑"}
                        {header.column.getIsSorted() === "desc" && " ↓"}
                      </TableCell>
                    ))}
                  </TableRow>
                ))}
              </TableHead>
              {rows}
            </Table>
          </TableContainer>
        )}
      </Box>
    </Box>
  );
}

interface VolunteerRowProps {
  volunteer: VolunteerAttendance;
  days: AttendanceDay[];
  isMobile: boolean;
  showDayNames: boolean;
  canEditAssessment: boolean;
  onAttendanceChange: (
    userDayId: number,
    attendance: Attendance,
  ) => Promise<void>;
  onAddAssessment: (
    userDayId: number,
    value: number,
    comment: string,
  ) => Promise<void>;
  onEditAssessment: (
    assessmentId: number,
    value: number | null,
    comment: string | null,
  ) => Promise<void>;
  onDeleteAssessment: (assessmentId: number) => Promise<void>;
  selectedAttendance: Attendance;
}

function VolunteerRow({
  volunteer,
  days,
  isMobile,
  showDayNames,
  canEditAssessment,
  onAttendanceChange,
  onAddAssessment,
  onEditAssessment,
  onDeleteAssessment,
  selectedAttendance,
}: VolunteerRowProps) {
  const { t } = useTranslation();

  const { first, roles } = volunteer;
  const renderAssignment = (item: AttendanceItem) => (
    <Box
      sx={{
        display: "flex",
        flexDirection: { xs: "row", lg: "column" },
        alignItems: "center",
        gap: 0.5,
        minWidth: 0,
      }}
    >
      <ButtonBase
        sx={{
          gap: 0.5,
          px: 0.5,
          borderRadius: 1,
          minHeight: { xs: 44, lg: 0 },
          textAlign: "start",
          "&:hover, &.Mui-focusVisible": { backgroundColor: "action.hover" },
        }}
        onClick={() => onAttendanceChange(item.user_day_id, selectedAttendance)}
      >
        {getAttendanceIcon(item.attendance)}
        <Typography component="span" variant="body2">
          {getAttendanceLabel(item.attendance, t)}
        </Typography>
      </ButtonBase>
      <AssessmentInput
        userDayId={item.user_day_id}
        assessments={item.assessments}
        canEdit={canEditAssessment}
        onAdd={onAddAssessment}
        onEdit={onEditAssessment}
        onDelete={onDeleteAssessment}
      />
    </Box>
  );

  const name = (
    <>
      <Typography
        variant="subtitle2"
        component={isMobile ? "h2" : "span"}
        display="block"
      >
        {first.user_name}
      </Typography>
      {first.user_telegram && (
        <Typography variant="caption" color="text.secondary">
          @{first.user_telegram}
        </Typography>
      )}
    </>
  );

  if (isMobile)
    return (
      <Paper
        component="li"
        variant="outlined"
        sx={{ minWidth: 0, overflowWrap: "anywhere" }}
      >
        <Box sx={{ px: 1.5, py: 1 }}>{name}</Box>
        {Array.from(roles, ([key, role]) => (
          <Box component="section" key={key}>
            <Typography
              component="h3"
              variant="body2"
              sx={{
                px: 1.5,
                py: 0.75,
                bgcolor: "action.hover",
                fontWeight: 500,
              }}
            >
              {role.position_name}
              {role.hall_name && <> · {role.hall_name}</>}
            </Typography>
            {Array.from(role.byDay.values(), (item) => (
              <Box
                key={item.user_day_id}
                sx={{
                  display: "flex",
                  alignItems: "center",
                  flexWrap: "wrap",
                  justifyContent: "space-between",
                  columnGap: 1,
                  minHeight: 44,
                  px: 1.5,
                  "& + &": { borderTop: 1, borderColor: "divider" },
                }}
              >
                {showDayNames && (
                  <Typography variant="body2">{item.day_name}</Typography>
                )}
                {renderAssignment(item)}
              </Box>
            ))}
          </Box>
        ))}
      </Paper>
    );

  return (
    <TableBody sx={{ "&:hover": { backgroundColor: "action.hover" } }}>
      {Array.from(roles, ([key, role], index) => (
        <TableRow key={key}>
          {index === 0 && (
            <TableCell
              component="th"
              scope="rowgroup"
              rowSpan={roles.size}
              sx={{ py: 0.5 }}
            >
              {name}
            </TableCell>
          )}
          <TableCell sx={{ py: 0.5 }}>{role.position_name}</TableCell>
          <TableCell sx={{ py: 0.5 }}>{role.hall_name ?? "—"}</TableCell>
          {days.map((day) => {
            const item = role.byDay.get(day.day_id);
            return (
              <TableCell key={day.day_id} align="center" sx={{ py: 0.5 }}>
                {item && renderAssignment(item)}
              </TableCell>
            );
          })}
        </TableRow>
      ))}
    </TableBody>
  );
}
