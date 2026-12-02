import React from "react";

export function Button({
  children,
  variant = "default",
  className = "",
  ...props
}: React.ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: "default" | "primary" | "danger" | "ghost";
}) {
  const base =
    "inline-flex items-center gap-2 rounded-lg px-3 py-2 text-sm font-medium transition-colors disabled:opacity-40 disabled:cursor-not-allowed";
  const variants: Record<string, string> = {
    default:
      "bg-vault-panel2 border border-vault-border hover:bg-vault-border text-vault-text",
    primary: "bg-vault-accent hover:bg-blue-500 text-white",
    danger: "bg-red-500/90 hover:bg-red-500 text-white",
    ghost: "hover:bg-vault-panel2 text-vault-muted hover:text-vault-text",
  };
  return (
    <button className={`${base} ${variants[variant]} ${className}`} {...props}>
      {children}
    </button>
  );
}

export function Card({
  children,
  className = "",
}: {
  children: React.ReactNode;
  className?: string;
}) {
  return (
    <div
      className={`rounded-xl border border-vault-border bg-vault-panel ${className}`}
    >
      {children}
    </div>
  );
}

export function Input(props: React.InputHTMLAttributes<HTMLInputElement>) {
  return (
    <input
      {...props}
      className={`w-full rounded-lg border border-vault-border bg-vault-panel2 px-3 py-2 text-sm text-vault-text outline-none focus:border-vault-accent ${props.className ?? ""}`}
    />
  );
}

export function Badge({
  children,
  tone = "default",
}: {
  children: React.ReactNode;
  tone?: "default" | "green" | "blue" | "amber" | "red" | "purple";
}) {
  const tones: Record<string, string> = {
    default: "bg-vault-panel2 text-vault-muted border-vault-border",
    green: "bg-emerald-500/15 text-emerald-300 border-emerald-500/30",
    blue: "bg-blue-500/15 text-blue-300 border-blue-500/30",
    amber: "bg-amber-500/15 text-amber-300 border-amber-500/30",
    red: "bg-red-500/15 text-red-300 border-red-500/30",
    purple: "bg-purple-500/15 text-purple-300 border-purple-500/30",
  };
  return (
    <span
      className={`inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-xs font-medium ${tones[tone]}`}
    >
      {children}
    </span>
  );
}

export function Progress({ value }: { value: number }) {
  return (
    <div className="h-2 w-full overflow-hidden rounded-full bg-vault-panel2">
      <div
        className="h-full rounded-full bg-gradient-to-r from-vault-accent to-vault-accent2 transition-all"
        style={{ width: `${Math.min(100, Math.max(0, value))}%` }}
      />
    </div>
  );
}

export function EmptyState({
  icon,
  title,
  hint,
}: {
  icon?: React.ReactNode;
  title: string;
  hint?: string;
}) {
  return (
    <div className="flex flex-col items-center justify-center gap-2 py-16 text-center text-vault-muted">
      {icon}
      <div className="text-lg font-medium text-vault-text">{title}</div>
      {hint && <div className="max-w-md text-sm">{hint}</div>}
    </div>
  );
}
