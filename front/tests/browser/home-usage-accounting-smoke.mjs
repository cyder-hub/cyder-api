#!/usr/bin/env node
// Exercise the built product/router and native V24 statistics instead of mocked retired endpoints.
import { runStatisticsSmoke } from "./fixtures/pre1OperationsStatistics.mjs";

await runStatisticsSmoke();
