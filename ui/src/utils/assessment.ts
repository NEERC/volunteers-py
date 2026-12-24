import type {
  AssessmentAuthorOut,
  AssessmentInAttendance,
} from "@/client/types.gen";

export const getAssessmentAuthorLabel = (
  author: AssessmentAuthorOut | null,
  t: (key: string) => string,
): string => {
  if (!author) return t("Unknown author");

  return `${author.first_name_en} ${author.last_name_en}`;
};

export function averageAssessment(assessments: AssessmentInAttendance[]) {
  if (!assessments.length) return null;
  const sum = assessments.reduce(
    (total, assessment) => total + assessment.value,
    0,
  );
  return Number((sum / assessments.length).toFixed(2));
}
