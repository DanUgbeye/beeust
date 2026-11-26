// Firefox exposes `browser`, Chromium browsers expose `chrome`; both give the
// same promise-based API in Manifest V3.
declare const browser: typeof chrome | undefined;
export const ext: typeof chrome = typeof browser !== "undefined" ? browser : chrome;

/** An error that crosses the wire with a protocol error code. */
export class ProtoError extends Error {
  constructor(
    readonly code: string,
    message: string,
  ) {
    super(message);
  }
}

export type Params = Record<string, unknown>;

/** Who is asking. Every agent has its own id; the label is only for people. */
export interface Agent {
  id: string;
  name: string;
}

/** The user's rules, sent with each request so they apply as soon as they change. */
export interface Policy {
  blocked_sites?: string[];
}

export interface Caller {
  agent?: Agent;
  policy: Policy;
}

export type Handler = (params: Params, caller: Caller) => unknown | Promise<unknown>;

export function tabParam(p: Params): number {
  if (typeof p.tab !== "number" || !Number.isInteger(p.tab)) {
    throw new ProtoError("invalid_params", "`tab` (an integer tab id) is required; list tabs with tabs.list");
  }
  return p.tab;
}

export function strParam(p: Params, name: string): string {
  const v = p[name];
  if (typeof v !== "string" || v === "") throw new ProtoError("invalid_params", `\`${name}\` (a string) is required`);
  return v;
}

export const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));
