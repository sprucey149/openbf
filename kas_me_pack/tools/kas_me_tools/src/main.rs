// KasMeTools — skeleton. Stages A/B/C of the Kashyyyk MEGA merge recipe.
// Not implemented yet: see Cargo.toml TODOs and ../README.md stage table.
// Driven by merge_kas_me.py (stage B/C call this binary) + spec.json.

fn main() {
    eprintln!("kas_me_tools: SKELETON — stages A/B/C not implemented yet.");
    eprintln!("This binary will merge manifest.ron / terrain / nav data using");
    eprintln!("OpenBF's own manifest+mungefs crates. See ../README.md.");
    std::process::exit(3);
}

// Planned subcommands (merge_kas_me.py invokes these):
//   kas_me_tools manifest --spec <spec.json> --bf1 <dir> --bf2 <dir> --out <dir>
//       Merge instances/paths/regions, transform BF1 into BF2's frame,
//       apply namespace rules + spec.additions, write the merged manifest.
//   kas_me_tools terrain  --spec <spec.json> --bf1 <dir> --bf2 <dir> --out <dir>
//       Resample + blend heightfields, union cutters, rebuild LODs.
//   kas_me_tools nav      --spec <spec.json> --bf1 <dir> --bf2 <dir> --out <dir>
//       Merge plnp/routes sidecars (format research pending).