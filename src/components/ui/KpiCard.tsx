import type { ReactNode } from "react";
import "./kpi-card.css";

type KpiCardProps = {
  tone: "blue" | "green" | "purple" | "cyan" | "amber" | "rose";
  icon: ReactNode;
  value: string;
  meta: string;
  label?: string;
  badge?: string | undefined;
};

export function KpiCard({ tone, icon, label, value, badge, meta }: KpiCardProps) {
  // Dashboard widgets supply their own heading and surface.
  const Container = label ? "article" : "div";
  return (
    <Container className={label ? "kpi-card kpi-card--compact" : "kpi-card"}>
      <div className="kpi-card__icon" data-tone={tone} aria-hidden="true">{icon}</div>
      <div className="kpi-card__body">
        {label && <span className="kpi-card__label">{label}</span>}
        <div className="kpi-card__row">
          <strong>{value}</strong>
          {badge && <span className="kpi-card__badge">{badge}</span>}
        </div>
        <span className="kpi-card__meta">{meta}</span>
      </div>
    </Container>
  );
}
