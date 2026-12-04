import { call } from "$lib/app/call";
import type { Task } from "$lib/tasks/api";

export type Review = { kind: "customer" | "policy" | "plan" | "event"; reason: "no_effective_date" | "review"; count: number; first: { id: string; name: string }[] };
export type Upcoming = { id: string; name: string; date: string; start_time: string | null; end_time: string | null; location: string | null; status: string; registered: number; capacity: number | null };
export type Today = { date: string; needs_you: Task[]; overdue: number; done: number; follow_ups: Task[]; events: Upcoming[]; review: Review[] };

export const today = () => call<Today>("today_get");
