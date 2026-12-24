import { ContentCopy, Download } from "@mui/icons-material";
import {
  Box,
  Button,
  IconButton,
  Snackbar,
  Tooltip,
  useMediaQuery,
  useTheme,
} from "@mui/material";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import {
  type AttendanceDay,
  attendanceTsv,
  type VolunteerAttendance,
} from "@/utils/attendance";

export function AttendanceExport({
  yearId,
  days,
  volunteers,
}: {
  yearId: string;
  days: AttendanceDay[];
  volunteers: VolunteerAttendance[];
}) {
  const { t } = useTranslation();
  const compact = useMediaQuery(useTheme().breakpoints.down("xl"));
  const [message, setMessage] = useState("");
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(attendanceTsv(volunteers, days, t));
      setMessage(t("Data copied to clipboard"));
    } catch {
      setMessage(t("Failed to copy to clipboard. Please try again."));
    }
  };
  const download = () => {
    const blob = new Blob([attendanceTsv(volunteers, days, t)], {
      type: "text/tab-separated-values;charset=utf-8",
    });
    const link = document.createElement("a");
    link.href = URL.createObjectURL(blob);
    link.download = `attendance-${yearId}.tsv`;
    link.click();
    URL.revokeObjectURL(link.href);
  };

  return (
    <Box sx={{ display: "flex", gap: 0.5, ml: "auto" }}>
      {[
        {
          label: t("Copy data"),
          icon: <ContentCopy fontSize="small" />,
          onClick: copy,
        },
        {
          label: t("Download data"),
          icon: <Download fontSize="small" />,
          onClick: download,
        },
      ].map(({ label, icon, onClick }) =>
        compact ? (
          <Tooltip key={label} title={label}>
            <span>
              <IconButton
                aria-label={label}
                onClick={onClick}
                disabled={!volunteers.length}
                sx={{ width: 44, height: 44 }}
              >
                {icon}
              </IconButton>
            </span>
          </Tooltip>
        ) : (
          <Button
            key={label}
            startIcon={icon}
            onClick={onClick}
            disabled={!volunteers.length}
            size="small"
          >
            {label}
          </Button>
        ),
      )}
      <Snackbar
        open={!!message}
        message={message}
        autoHideDuration={3000}
        onClose={() => setMessage("")}
      />
    </Box>
  );
}
