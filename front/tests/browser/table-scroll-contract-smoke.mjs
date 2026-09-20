#!/usr/bin/env node

import { spawn } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const browserDirectory = dirname(fileURLToPath(import.meta.url));
const child = spawn(
  process.execPath,
  [join(browserDirectory, "r102-image-management-smoke.mjs"), "--tables-only"],
  { stdio: "inherit", env: process.env },
);

const status = await new Promise((resolve) => {
  child.once("exit", (code, signal) => resolve(signal ? 1 : (code ?? 1)));
});
process.exitCode = status;
