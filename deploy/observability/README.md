# Cyder reference monitoring assets

These assets are static examples for an operator-owned Prometheus/Grafana installation. They do not deploy monitoring or provide provider/global capacity certification.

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

Import `grafana-dashboard.json`, select an existing Prometheus datasource, and select the instance. Six panels reference registered metrics only. No User, Key, Request ID, email, destination URL, header or free error is a series label. The supervised directory contains ten tasks, including the performance writer and the Evidence post-commit owner.

The seven external reference rules distinguish missing target, unavailable scrape, wrong task catalog, task degradation, series budget exhaustion, no traffic and whole-request degradation. A scrape failure cannot distinguish a dead process from auth/network failure; use an external service manager or host probe for process liveness. Absent counters and no traffic do not certify healthy upstreams. Gateway event evaluation and notification delivery, their two task owners, queue/transport series and associated panels/rules have retired. These assets have no gateway notification configuration or delivery integration.

The process P95 panel uses existing coarse Prometheus duration buckets and process-lifetime counters. It differs from management historical versioned integer histograms, bounded quantiles, low-sample and coverage semantics. No historical percentile accuracy claim or replacement histogram is introduced. Rates handle counter resets; process start timestamps show restarts. Data replay or summing different currencies is not performed.

Run the pinned static validators from the repository root:

```sh
docker run --rm --entrypoint /bin/promtool -v "$PWD/deploy/observability:/work:ro" prom/prometheus:v3.5.0 check rules /work/prometheus.rules.yaml
docker run --rm --entrypoint /bin/promtool -v "$PWD/deploy/observability:/work:ro" prom/prometheus:v3.5.0 test rules /work/prometheus.rules.test.yaml
node --test front/tests/observability-assets.test.mjs
```

The ten synthetic scenarios cover every reference alert in each scenario, including absent target, restart and counter reset, no traffic, minimum samples, fixed ten tasks, missing catalog entry, degradable task and budget exhaustion. They validate expressions and examples, not an external deployment or reachability. Million-scale data tests/verification are explicitly skipped and no longer required.

For an alert, check scrape status and dedicated credentials first, then the fixed task catalog and management runtime views. Match actual request records and posted wallet evidence when diagnosing business failures. Series-budget exhaustion leaves aggregate request metrics available while new Provider/Source series are rejected for this process.
