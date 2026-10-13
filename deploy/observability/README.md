# Cyder reference monitoring assets

These assets are static examples for an operator-owned Prometheus/Grafana installation. They do not deploy monitoring, change the gateway notification destinations, or provide provider/global capacity certification.

Enable the current product `prometheus.enabled` setting. The only machine endpoint is `GET /metrics` on the main listener. Use its dedicated Bearer secret or trusted network isolation. Set the scrape target to the actual listener and retain the job name `cyder-api` used by these examples. Keep credentials in an operator-managed file; no database, Secret, proxy or exporter environment override is introduced.

```yaml
scrape_configs:
  - job_name: cyder-api
    scrape_interval: 30s
    metrics_path: /metrics
    authorization:
      type: Bearer
      credentials_file: /etc/prometheus/cyder-metrics-token
    static_configs:
      - targets: ['127.0.0.1:3000'] # Example address; match the configured listener.
rule_files:
  - /etc/prometheus/prometheus.rules.yaml
```

Import `grafana-dashboard.json`, select an existing Prometheus datasource, and select the instance. Thirteen panels reference registered metrics only. No User, Key, Request ID, email, destination URL, header or free error is a series label. Rule categories and observations, two channels and closed admission/attempt results have bounded cardinality. The supervised directory contains twelve tasks, including the performance writer.

The twelve external reference rules distinguish missing target, unavailable scrape, wrong task catalog, task degradation, unknown/stale queue observation, backlog/age, admission loss, transport failure, series budget exhaustion, no traffic and whole-request degradation. A scrape failure cannot distinguish a dead process from auth/network failure; use an external service manager or host probe for process liveness. Absent counters and no traffic do not certify healthy upstreams. Unknown/no-samples/building rule observations never imply recovery.

Queue counts/oldest age are bounded read-only snapshots published by the existing evaluation owner, never read during a scrape. Always combine them with the known flag and freshness timestamp. Failed observations retain the last numbers and mark unknown. Age applies only to a known fresh nonempty queue. Pending has the fixed10000 limit; sender slots have the fixed4 limit and include claims/result database work as well as network I/O. SMTP acceptance means only relay acceptance; UNKNOWN can lead to duplicate delivery on retry. Permanent historical leases/attempts are not replayed into process counters. Admission backpressure describes suppressed admission, not a lost accepted delivery. Inspect management event/delivery records for durable details.

The process P95 panel uses existing coarse Prometheus duration buckets and process-lifetime counters. It differs from management historical versioned integer histograms, bounded quantiles, low-sample and coverage semantics. No historical percentile accuracy claim or replacement histogram is introduced. Rates handle counter resets; process start timestamps show restarts. Data replay or summing different currencies is not performed.

Run the pinned static validators from the repository root:

```sh
docker run --rm --entrypoint /bin/promtool -v "$PWD/deploy/observability:/work:ro" prom/prometheus:v3.5.0 check rules /work/prometheus.rules.yaml
docker run --rm --entrypoint /bin/promtool -v "$PWD/deploy/observability:/work:ro" prom/prometheus:v3.5.0 test rules /work/prometheus.rules.test.yaml
node --test front/tests/observability-assets.test.mjs
```

The synthetic tests cover every reference alert in each scenario, including absent target, restart, no traffic, unknown/stale observations, minimum samples, fixed twelve tasks, budget exhaustion, queue pressure/age and delivery ambiguity. Tool semantics follow the [official Prometheus rule-test documentation](https://prometheus.io/docs/prometheus/latest/configuration/unit_testing_rules/). They validate expressions and examples, not an external deployment, reachability or final notification delivery. Million-scale data tests/verification are explicitly skipped and no longer required.

For an alert, check scrape status and the dedicated credentials first, then the fixed task catalog. Distinguish unknown/stale queue data from an empty queue. Follow current management event records for observation, silence, delivery and attempt details; match actual request records and posted wallet evidence when diagnosing business failures. Series-budget exhaustion leaves aggregate request metrics available while new Provider/Source series are rejected for this process.
