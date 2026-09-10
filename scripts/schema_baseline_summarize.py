#!/usr/bin/env python3
"""Validate R9.9 baseline logs and write compact median/range evidence."""

import argparse
import json
from pathlib import Path
import re
import statistics


DATABASE_SCALES = (1_000, 5_000, 10_000)
PIPELINE_SCALES = (20, 50, 100)
BACKENDS = ("sqlite", "postgres17")
REPETITIONS = (1, 2, 3)


def fields(line: str) -> dict[str, str]:
    return dict(re.findall(r"([a-z0-9_]+)=([^ ]+)", line))


def rows_for(path: Path, prefix: str) -> list[dict[str, str]]:
    return [
        fields(line)
        for line in path.read_text().splitlines()
        if line.startswith(prefix)
    ]


def validate_matrix(rows, scales, label):
    expected = {
        (backend, repetition, scale)
        for backend in BACKENDS
        for repetition in REPETITIONS
        for scale in scales
    }
    actual = {
        (row["backend"], int(row["repetition"]), int(row["rows"]))
        for row in rows
    }
    if actual != expected or len(rows) != len(expected):
        raise SystemExit(
            f"{label} matrix mismatch: expected={sorted(expected)} actual={sorted(actual)}"
        )


def distribution(values):
    numeric = [int(value) for value in values]
    return {
        "median": int(statistics.median(numeric)),
        "min": min(numeric),
        "max": max(numeric),
    }


def aggregate(rows, scales, metrics):
    result = {}
    for backend in BACKENDS:
        result[backend] = {}
        for scale in scales:
            selected = [
                row
                for row in rows
                if row["backend"] == backend and int(row["rows"]) == scale
            ]
            result[backend][str(scale)] = {
                metric: distribution(row[metric] for row in selected)
                for metric in metrics
            }
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--database-log", type=Path, required=True)
    parser.add_argument("--pipeline-log", type=Path, required=True)
    parser.add_argument("--build-log", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()

    database = [
        row
        for row in rows_for(args.database_log, "R99_CAPACITY ")
        if "rows" in row
    ]
    writes = rows_for(args.database_log, "R99_WRITE_COUNTS ")
    reads = rows_for(args.database_log, "R99_READ_COUNTS ")
    pipeline = rows_for(args.pipeline_log, "R99_PIPELINE ")
    sql_counts = rows_for(args.pipeline_log, "R99_SQL_COUNTS ")
    drains = rows_for(args.pipeline_log, "R99_DRAIN ")
    validate_matrix(database, DATABASE_SCALES, "database")
    validate_matrix(writes, DATABASE_SCALES, "database SQL")
    validate_matrix(reads, DATABASE_SCALES, "database reads")
    validate_matrix(pipeline, PIPELINE_SCALES, "pipeline")
    validate_matrix(sql_counts, PIPELINE_SCALES, "pipeline SQL")
    validate_matrix(drains, (100,), "pipeline drain")
    read_index = {
        (row["backend"], int(row["repetition"]), int(row["rows"])): row
        for row in reads
    }
    for row in database:
        key = (row["backend"], int(row["repetition"]), int(row["rows"]))
        row.update(read_index[key])

    builds = []
    environment = None
    for line in args.build_log.read_text().splitlines():
        if not line.startswith("{"):
            continue
        value = json.loads(line)
        if "environment" in value:
            environment = value["environment"]
        elif "target_cache" in value:
            builds.append(value)
    expected_builds = {
        (repetition, cache)
        for repetition in REPETITIONS
        for cache in ("cold-target", "warm-target")
    }
    actual_builds = {
        (int(row["repetition"]), row["target_cache"]) for row in builds
    }
    if actual_builds != expected_builds or any(row["exit_code"] for row in builds):
        raise SystemExit("build matrix is incomplete or contains a failure")

    summary = {
        "database": aggregate(
            database,
            DATABASE_SCALES,
            (
                "elapsed_us",
                "batch_p50_us",
                "batch_p99_us",
                "replay_us",
                "list_us",
                "transform_us",
                "detail_us",
                "storage_bytes",
                "peak_rss_kib",
                "max_envelope_bytes",
            ),
        ),
        "database_statement_counts": aggregate(
            writes,
            DATABASE_SCALES,
            ("statement_p50", "statement_p99"),
        ),
        "pipeline": aggregate(
            pipeline,
            PIPELINE_SCALES,
            (
                "ingest_us",
                "analysis_query_us",
                "analysis_rebuild_us",
                "metrics_repair_us",
                "queue_peak",
                "buffered_bytes_peak",
                "in_flight_peak",
                "rss_kib",
                "storage_bytes",
            ),
        ),
        "pipeline_statement_counts": aggregate(
            sql_counts,
            PIPELINE_SCALES,
            ("analysis_query", "analysis_rebuild", "metrics_repair"),
        ),
        "build": {
            cache: {
                "elapsed_microseconds": distribution(
                    round(row["elapsed_seconds"] * 1_000_000)
                    for row in builds
                    if row["target_cache"] == cache
                ),
                "peak_rss_kib": distribution(
                    row["peak_rss_kib"]
                    for row in builds
                    if row["target_cache"] == cache
                ),
            }
            for cache in ("cold-target", "warm-target")
        },
        "environment": environment,
        "verified_points": {
            "database": len(database),
            "pipeline": len(pipeline),
            "build": len(builds),
        },
    }
    args.output.write_text(json.dumps(summary, indent=2, sort_keys=True) + "\n")


if __name__ == "__main__":
    main()
