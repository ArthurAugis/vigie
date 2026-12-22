import { count } from "../../format";

export function Certificate({ days }: { days: number | null }) {
  if (days === null) return null;
  if (days < 0) return <span className="text-critical">Certificate expired</span>;
  return <span className={days < 14 ? "text-warning" : ""}>Certificate: {count(days)} d left</span>;
}
