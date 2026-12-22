fn main() {
    // The major version names the hardware generation, so only a new tag changes it.
    edf_build::emit_version_env_with(
        "INTERCOM",
        env!("CARGO_PKG_VERSION"),
        edf_build::BreakingChange::BumpsMinor,
    );
}
