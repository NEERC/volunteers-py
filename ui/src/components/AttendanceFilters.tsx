import { FilterList } from "@mui/icons-material";
import {
  Box,
  Button,
  Checkbox,
  Dialog,
  DialogActions,
  DialogContent,
  DialogTitle,
  FormControl,
  InputLabel,
  MenuItem,
  Select,
} from "@mui/material";
import { useId, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  ATTENDANCE_OPTIONS,
  type AttendanceItem,
  type AttendanceSearch,
  getAttendanceLabel,
} from "@/utils/attendance";

function MultiSelect<T extends string | number>({
  label,
  options,
  value = [],
  onChange,
}: {
  label: string;
  options: Map<T, string>;
  value?: T[];
  onChange: (selection: T[] | undefined) => void;
}) {
  const id = useId();
  return (
    <FormControl size="small" fullWidth sx={{ minWidth: 0 }}>
      <InputLabel id={id}>{label}</InputLabel>
      <Select<T[]>
        multiple
        labelId={id}
        label={label}
        value={value}
        renderValue={(values) =>
          values.map((key) => options.get(key) ?? key).join(", ")
        }
        onChange={(event) => {
          const selected = event.target.value;
          if (Array.isArray(selected))
            onChange(selected.length ? selected : undefined);
        }}
      >
        {Array.from(options, ([key, name]) => (
          <MenuItem key={key} value={key}>
            <Checkbox
              size="small"
              checked={value.includes(key)}
              tabIndex={-1}
              disableRipple
            />
            {name}
          </MenuItem>
        ))}
      </Select>
    </FormControl>
  );
}

export function AttendanceFilters({
  items,
  search,
  onChange,
  isMobile,
}: {
  items: AttendanceItem[];
  search: AttendanceSearch;
  onChange: (next: AttendanceSearch) => void;
  isMobile: boolean;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const { positions, halls, statuses } = useMemo(() => {
    const positions = new Map<number, string>();
    const halls = new Map<number | "none", string>();
    for (const item of items) {
      positions.set(item.position_id, item.position_name);
      halls.set(item.hall_id ?? "none", item.hall_name ?? t("No Hall"));
    }
    const statuses = new Map(
      ATTENDANCE_OPTIONS.map((status) => [
        status,
        getAttendanceLabel(status, t),
      ]),
    );
    return { positions, halls, statuses };
  }, [items, t]);

  const count = [search.positions, search.halls, search.statuses].filter(
    (values) => values?.length,
  ).length;
  const fields = (
    <>
      <MultiSelect
        label={t("Filter by position")}
        options={positions}
        value={search.positions}
        onChange={(positions) => onChange({ ...search, positions })}
      />
      <MultiSelect
        label={t("Filter by hall")}
        options={halls}
        value={search.halls}
        onChange={(halls) => onChange({ ...search, halls })}
      />
      <MultiSelect
        label={t("Filter by status")}
        options={statuses}
        value={search.statuses}
        onChange={(statuses) => onChange({ ...search, statuses })}
      />
    </>
  );
  const reset = (
    <Button
      disabled={!count}
      onClick={() => onChange({ day: search.day })}
      sx={{ whiteSpace: "nowrap", flexShrink: 0 }}
    >
      {t("Reset filters")}
    </Button>
  );

  if (!isMobile)
    return (
      <Box sx={{ display: "flex", gap: 1.5, alignItems: "center", mb: 0.5 }}>
        {fields}
        {reset}
      </Box>
    );

  return (
    <>
      <Button
        variant={count ? "contained" : "outlined"}
        startIcon={<FilterList />}
        sx={{ minHeight: 44 }}
        onClick={() => setOpen(true)}
      >
        {t("Filters")}
        {count > 0 && ` (${count})`}
      </Button>
      <Dialog
        open={open}
        onClose={() => setOpen(false)}
        fullWidth
        maxWidth="xs"
      >
        <DialogTitle>{t("Filters")}</DialogTitle>
        <DialogContent dividers sx={{ display: "grid", gap: 2, py: 2.5 }}>
          {fields}
        </DialogContent>
        <DialogActions sx={{ flexWrap: "wrap" }}>
          {reset}
          <Button onClick={() => setOpen(false)}>{t("Close")}</Button>
        </DialogActions>
      </Dialog>
    </>
  );
}
