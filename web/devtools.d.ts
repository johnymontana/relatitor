import type { createRegistry } from "./sdk.js";

/** Call on an explicit host action in the top-level localhost application. */
export function connectDevTools(options: {
  extensionId: string;
  registry: ReturnType<typeof createRegistry>;
  app: string;
  ttl?: number;
}): { ready: Promise<void>; closed: Promise<void>; revoke(): void };
