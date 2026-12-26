//! Bounded cumulative metrics. Registries belong to their callers.
mod trace;
use std::fmt::Write;
pub use trace::Context;

/// Static application metadata only. Map selected patterns through a fixed allowlist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Http {
    method: &'static str,
    route: &'static str,
    status: &'static str,
}

impl Http {
    pub fn new(method: &[u8], route: &'static str, status: u16) -> Self {
        let method = match method {
            b"GET" => "GET",
            b"HEAD" => "HEAD",
            b"POST" => "POST",
            b"PUT" => "PUT",
            b"PATCH" => "PATCH",
            b"DELETE" => "DELETE",
            b"OPTIONS" => "OPTIONS",
            _ => "OTHER",
        };
        let status = match status / 100 {
            1 => "1xx",
            2 => "2xx",
            3 => "3xx",
            4 => "4xx",
            5 => "5xx",
            _ => "other",
        };
        let route = if route.len() <= 128
            && route.starts_with('/')
            && route
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b':' | b'_' | b'-' | b'.'))
        {
            route
        } else {
            "unmatched"
        };
        Self {
            method,
            route,
            status,
        }
    }
}

pub const BOUNDS_US: [u64; 6] = [100, 1000, 10000, 100000, 1000000, 10000000];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Counter(u64),
    Gauge(i64),
    Histogram {
        buckets: [u64; 6],
        count: u64,
        sum_us: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Series {
    pub name: &'static str,
    pub http: Option<Http>,
    pub value: Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub series: Vec<Series>,
    pub dropped: u64,
}

pub struct Registry {
    limit: usize,
    data: Snapshot,
}

impl Registry {
    pub fn new(limit: usize) -> Option<Self> {
        if !(1..=4096).contains(&limit) {
            return None;
        }
        Some(Self {
            limit,
            data: Snapshot {
                series: Vec::new(),
                dropped: 0,
            },
        })
    }
    pub fn snapshot(&self) -> Snapshot {
        self.data.clone()
    }

    pub fn add(&mut self, name: &'static str, delta: u64) -> bool {
        self.record(name, None, Value::Counter(delta))
    }
    pub fn set(&mut self, name: &'static str, value: i64) -> bool {
        self.record(name, None, Value::Gauge(value))
    }
    pub fn observe_us(&mut self, name: &'static str, elapsed: u64) -> bool {
        self.duration(name, None, elapsed)
    }
    /// Caller supplies monotonic microsecond ticks. Clock regression drops the sample.
    pub fn http(&mut self, labels: Http, start: u64, end: u64) -> bool {
        if end < start {
            return self.drop_sample();
        }
        self.duration("http_server_duration", Some(labels), end - start)
    }
    fn drop_sample(&mut self) -> bool {
        self.data.dropped = self.data.dropped.saturating_add(1);
        false
    }
    fn duration(&mut self, name: &'static str, http: Option<Http>, elapsed: u64) -> bool {
        let mut buckets = [0; 6];
        for (i, bound) in BOUNDS_US.iter().enumerate() {
            if elapsed <= *bound {
                buckets[i] = 1;
            }
        }
        self.record(
            name,
            http,
            Value::Histogram {
                buckets,
                count: 1,
                sum_us: elapsed,
            },
        )
    }
    fn record(&mut self, name: &'static str, http: Option<Http>, value: Value) -> bool {
        if name.len() > 64
            || !name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            || (http.is_none() && name == "http_server_duration")
        {
            return self.drop_sample();
        }
        for series in &mut self.data.series {
            if series.name != name || series.http != http {
                continue;
            }
            match (&mut series.value, value) {
                (Value::Counter(n), Value::Counter(delta)) => *n = n.saturating_add(delta),
                (Value::Gauge(n), Value::Gauge(v)) => *n = v,
                (
                    Value::Histogram {
                        buckets,
                        count,
                        sum_us,
                    },
                    Value::Histogram {
                        buckets: sample,
                        sum_us: elapsed,
                        ..
                    },
                ) => {
                    for (slot, n) in buckets.iter_mut().zip(sample.iter()) {
                        *slot = slot.saturating_add(*n);
                    }
                    *count = count.saturating_add(1);
                    *sum_us = sum_us.saturating_add(elapsed);
                }
                _ => return self.drop_sample(),
            }
            return true;
        }
        if self.data.series.len() >= self.limit {
            return self.drop_sample();
        }
        self.data.series.push(Series { name, http, value });
        true
    }

    /// Prometheus 0.0.4. Type-specific prefixes keep generated sample names disjoint.
    pub fn prometheus(&self) -> String {
        let mut out = format!(
            "# TYPE pack_dropped_total counter\npack_dropped_total {}\n",
            self.data.dropped
        );
        let mut http_header = false;
        for s in &self.data.series {
            let name = s.name;
            match &s.value {
                Value::Counter(n) => {
                    let _ = writeln!(
                        out,
                        "# TYPE pack_counter_{name}_total counter\npack_counter_{name}_total {n}"
                    );
                }
                Value::Gauge(n) => {
                    let _ = writeln!(out, "# TYPE pack_gauge_{name} gauge\npack_gauge_{name} {n}");
                }
                Value::Histogram { .. } if s.http.is_none() => write_histogram(&mut out, s, true),
                Value::Histogram { .. } => {
                    http_header = true;
                }
            }
        }
        if http_header {
            let mut first = true;
            for s in &self.data.series {
                if s.http.is_some() {
                    write_histogram(&mut out, s, first);
                    first = false;
                }
            }
        }
        out
    }
}

fn write_histogram(out: &mut String, s: &Series, first: bool) {
    let Value::Histogram {
        buckets,
        count,
        sum_us,
    } = &s.value
    else {
        return;
    };
    let name = if s.http.is_some() {
        String::from("pack_http_server_duration_microseconds")
    } else {
        format!("pack_duration_{}_microseconds", s.name)
    };
    if first {
        let _ = writeln!(out, "# TYPE {name} histogram");
    }
    let mut labels = String::new();
    let mut extra = String::new();
    if let Some(h) = s.http {
        let fields = format!(
            "method=\"{}\",route=\"{}\",status=\"{}\"",
            h.method, h.route, h.status
        );
        labels = format!("{{{fields}}}");
        extra = format!("{fields},");
    }
    for (i, bound) in BOUNDS_US.iter().enumerate() {
        let _ = writeln!(out, "{name}_bucket{{{extra}le=\"{bound}\"}} {}", buckets[i]);
    }
    let _=writeln!(out,"{name}_bucket{{{extra}le=\"+Inf\"}} {count}\n{name}_sum{labels} {sum_us}\n{name}_count{labels} {count}");
}

#[cfg(test)]
mod tests;
