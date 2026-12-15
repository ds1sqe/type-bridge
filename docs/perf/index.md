---
hide:
  - toc
---

# Performance

The `Perf` workflow records benchmark history after successful `master` CI
runs. The live SDK pipelines use TypeDB `3.16.0-rc1`. Each chart plots one
metric over the recorded commits. Dashed lines mark the first commit of
each package version. On GitHub-hosted runners, instruction counts are
more stable than wall times.

<div id="perf-dashboard" markdown="0"
     data-index="data.json"
     data-script="assets/uPlot.iife.min.js"
     data-style="assets/uPlot.min.css"
     data-repo="https://github.com/ds1sqe/type-bridge">
  <p class="perf-status">Loading performance data...</p>
  <noscript><p>The dashboard needs JavaScript.</p></noscript>
</div>

**Released versions** shows the latest stored measurements for six CRUD
operations in Python and Node. The `head` bar can refer to an earlier commit.
The comparison is skipped until the final performance pass: head refuses
TypeDB 3.14.0, and released 2.3.x packages cannot parse `3.16.0-rc0`.
Every other chart keeps updating from master, nightly, manual and release
runs.

See [Performance tracking](../development/performance.md) for how the data is
produced and how to add a metric.
