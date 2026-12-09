//! Integration tests for `ourio-stack`: default stack launch, plain-shell
//! recovery, binary fallbacks, `0700`/`0600` permissions, malformed config
//! recovery, and zero silent migration (SHA-256 invariance).

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use ourio_stack::{
    BinaryProbe, EffectiveStackMode, LaunchEnv, ManagedPaths, PathBinaryProbe,
    StackConfig, StackError, StackMode, StackWarning, load_stack_config,
    materialize_defaults, parse_stack_config, resolve_launch_plan,
    resolve_ourio_config_dir,
};
use tempfile::TempDir;

type TestResult = Result<(), Box<dyn Error>>;

struct FakeProbe {
    bins: BTreeMap<String, PathBuf>,
}

impl FakeProbe {
    fn with_bins(entries: &[(&str, &str)]) -> Self {
        let bins = entries
            .iter()
            .map(|(name, path)| ((*name).to_string(), PathBuf::from(path)))
            .collect();
        Self { bins }
    }
}

impl BinaryProbe for FakeProbe {
    fn find_binary(&self, name: &str) -> Option<PathBuf> {
        self.bins.get(name).cloned()
    }
}

/// Pure-Rust SHA-256 (FIPS 180-4) with zero external crates and zero indexing.
fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a_2f98,
        0x7137_4491,
        0xb5c0_fbcf,
        0xe9b5_dba5,
        0x3956_c25b,
        0x59f1_11f1,
        0x923f_82a4,
        0xab1c_5ed5,
        0xd807_aa98,
        0x1283_5b01,
        0x2431_85be,
        0x550c_7dc3,
        0x72be_5d74,
        0x80de_b1fe,
        0x9bdc_06a7,
        0xc19b_f174,
        0xe49b_69c1,
        0xefbe_4786,
        0x0fc1_9dc6,
        0x240c_a1cc,
        0x2de9_2c6f,
        0x4a74_84aa,
        0x5cb0_a9dc,
        0x76f9_88da,
        0x983e_5152,
        0xa831_c66d,
        0xb003_27c8,
        0xbf59_7fc7,
        0xc6e0_0bf3,
        0xd5a7_9147,
        0x06ca_6351,
        0x1429_2967,
        0x27b7_0a85,
        0x2e1b_2138,
        0x4d2c_6dfc,
        0x5338_0d13,
        0x650a_7354,
        0x766a_0abb,
        0x81c2_c92e,
        0x9272_2c85,
        0xa2bf_e8a1,
        0xa81a_664b,
        0xc24b_8b70,
        0xc76c_51a3,
        0xd192_e819,
        0xd699_0624,
        0xf40e_3585,
        0x106a_a070,
        0x19a4_c116,
        0x1e37_6c08,
        0x2748_774c,
        0x34b0_bcb5,
        0x391c_0cb3,
        0x4ed8_aa4a,
        0x5b9c_ca4f,
        0x682e_6ff3,
        0x748f_82ee,
        0x78a5_636f,
        0x84c8_7814,
        0x8cc7_0208,
        0x90be_fffa,
        0xa450_6ceb,
        0xbef9_a3f7,
        0xc671_78f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = data.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for block in padded.as_chunks::<64>().0 {
        let mut w = [0_u32; 64];
        for (slot, word) in w.iter_mut().take(16).zip(block.as_chunks::<4>().0) {
            *slot = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let w15 = w.get(i - 15).copied().unwrap_or(0);
            let w2 = w.get(i - 2).copied().unwrap_or(0);
            let w16 = w.get(i - 16).copied().unwrap_or(0);
            let w7 = w.get(i - 7).copied().unwrap_or(0);
            let s0 = w15.rotate_right(7) ^ w15.rotate_right(18) ^ (w15 >> 3);
            let s1 = w2.rotate_right(17) ^ w2.rotate_right(19) ^ (w2 >> 10);
            if let Some(slot) = w.get_mut(i) {
                *slot = w16.wrapping_add(s0).wrapping_add(w7).wrapping_add(s1);
            }
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for (wi, ki) in w.iter().zip(K.iter()) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(*ki)
                .wrapping_add(*wi);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        let delta = [a, b, c, d, e, f, g, hh];
        for (acc, val) in h.iter_mut().zip(delta.iter()) {
            *acc = acc.wrapping_add(*val);
        }
    }

    let mut out = String::with_capacity(64);
    for word in h {
        use std::fmt::Write;
        let _ = write!(&mut out, "{word:08x}");
    }
    out
}

fn hash_file(path: &Path) -> Result<String, Box<dyn Error>> {
    let bytes = fs::read(path)?;
    Ok(sha256_hex(&bytes))
}

#[test]
fn default_mode_resolves_zellij_and_atuin_under_xdg_ourio() -> TestResult {
    let tmp = TempDir::new()?;
    let xdg_config = tmp.path().join("xdg-config");
    let home = tmp.path().join("home");
    let env = LaunchEnv {
        xdg_config_home: Some(xdg_config.clone()),
        home: Some(home),
        shell: Some("/usr/bin/fish".to_string()),
        xdg_data_dirs: Some("/usr/local/share:/usr/share".to_string()),
        path: None,
    };
    let probe = FakeProbe::with_bins(&[
        ("zellij", "/usr/bin/zellij"),
        ("atuin", "/usr/bin/atuin"),
    ]);

    let plan = resolve_launch_plan(false, &StackConfig::default(), &env, &probe);
    let expected_root = xdg_config.join("ourio");
    let expected_zellij = expected_root.join("zellij");
    let expected_atuin = expected_root.join("atuin");
    let expected_shell_data = expected_root.join("shell");

    assert_eq!(plan.mode, EffectiveStackMode::FullStack);
    assert!(plan.mode.uses_zellij());
    assert_eq!(plan.program, "/usr/bin/zellij");
    assert_eq!(
        plan.args,
        vec![
            "--config-dir".to_string(),
            expected_zellij.to_string_lossy().to_string(),
        ]
    );
    assert_eq!(
        plan.env.get("OURIO_STACK_MODE").map(String::as_str),
        Some("default")
    );
    assert_eq!(
        plan.env.get("ZELLIJ_CONFIG_DIR").map(String::as_str),
        Some(expected_zellij.to_string_lossy().as_ref())
    );
    assert_eq!(
        plan.env.get("ATUIN_CONFIG_DIR").map(String::as_str),
        Some(expected_atuin.to_string_lossy().as_ref())
    );
    assert_eq!(
        plan.env.get("XDG_DATA_DIRS").map(String::as_str),
        Some(
            format!(
                "{}:/usr/local/share:/usr/share",
                expected_shell_data.display()
            )
            .as_str()
        )
    );
    assert!(plan.plugin_bridge_enabled);
    assert!(plan.automation_socket_enabled);
    assert!(plan.warnings.is_empty());
    assert_eq!(
        plan.managed_paths,
        Some(ManagedPaths::from_root(expected_root))
    );
    Ok(())
}

#[test]
fn materialize_defaults_creates_private_permissions_and_od5_atuin_defaults() -> TestResult
{
    let tmp = TempDir::new()?;
    let xdg_config = tmp.path().join("xdg-config");
    let ourio_root = resolve_ourio_config_dir(Some(&xdg_config), None);
    assert_eq!(ourio_root, xdg_config.join("ourio"));

    let paths = ManagedPaths::from_root(ourio_root);
    materialize_defaults(&paths)?;

    #[cfg(unix)]
    {
        for dir in [
            &paths.root,
            &paths.zellij_dir,
            &paths.atuin_dir,
            &paths.shell_data_dir,
        ] {
            let mode = fs::metadata(dir)?.permissions().mode() & 0o777;
            assert_eq!(mode, 0o700, "dir {} must be 0700", dir.display());
        }
        for file in [
            &paths.stack_config,
            &paths.zellij_config,
            &paths.atuin_config,
            &paths.fish_atuin_hook,
        ] {
            let mode = fs::metadata(file)?.permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "file {} must be 0600", file.display());
        }
    }

    let atuin_toml = fs::read_to_string(&paths.atuin_config)?;
    let parsed: toml::Value = toml::from_str(&atuin_toml)?;
    assert_eq!(
        parsed.get("auto_sync").and_then(toml::Value::as_bool),
        Some(false)
    );
    assert_eq!(
        parsed.get("update_check").and_then(toml::Value::as_bool),
        Some(false)
    );
    assert_eq!(
        parsed.get("secrets_filter").and_then(toml::Value::as_bool),
        Some(true)
    );
    assert_eq!(
        parsed
            .get("output")
            .and_then(|t| t.get("enabled"))
            .and_then(toml::Value::as_bool),
        Some(false)
    );
    assert_eq!(
        parsed
            .get("threads")
            .and_then(|t| t.get("enabled"))
            .and_then(toml::Value::as_bool),
        Some(false)
    );

    let fish_hook = fs::read_to_string(&paths.fish_atuin_hook)?;
    assert!(
        fish_hook.contains("atuin init fish --disable-up-arrow"),
        "fish hook must bind Ctrl-R while preserving Up-arrow"
    );

    let stack_cfg = load_stack_config(&paths.stack_config)?;
    assert_eq!(stack_cfg.mode(), StackMode::Default);
    Ok(())
}

#[test]
fn zero_silent_migration_leaves_preexisting_user_configs_sha256_identical() -> TestResult
{
    let tmp = TempDir::new()?;
    let home = tmp.path().join("home");
    let xdg_config = home.join(".config");

    let user_files = [
        (
            xdg_config.join("rio/config.toml"),
            "cursor-shape = \"block\"\n",
        ),
        (
            xdg_config.join("zellij/config.kdl"),
            "theme \"custom-user\"\n",
        ),
        (xdg_config.join("atuin/config.toml"), "auto_sync = true\n"),
        (xdg_config.join("fish/config.fish"), "set -gx USER_FISH 1\n"),
        (home.join(".bashrc"), "export USER_BASH=1\n"),
        (home.join(".zshrc"), "export USER_ZSH=1\n"),
    ];

    let mut before_hashes = BTreeMap::new();
    for (path, contents) in &user_files {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, contents)?;
        before_hashes.insert(path.clone(), hash_file(path)?);
    }

    let env = LaunchEnv {
        xdg_config_home: Some(xdg_config.clone()),
        home: Some(home.clone()),
        shell: Some("/usr/bin/fish".to_string()),
        xdg_data_dirs: None,
        path: None,
    };
    let probe = FakeProbe::with_bins(&[
        ("zellij", "/usr/bin/zellij"),
        ("atuin", "/usr/bin/atuin"),
    ]);

    let plan = resolve_launch_plan(false, &StackConfig::default(), &env, &probe);
    let paths = plan
        .managed_paths
        .as_ref()
        .ok_or("default mode must return managed paths")?;
    materialize_defaults(paths)?;

    for (path, before) in &before_hashes {
        let after = hash_file(path)?;
        assert_eq!(
            before,
            &after,
            "user file {} must not be modified by ourio-stack",
            path.display()
        );
    }

    assert!(xdg_config.join("ourio/atuin/config.toml").is_file());
    assert!(xdg_config.join("ourio/zellij/config.kdl").is_file());
    Ok(())
}

#[test]
fn cli_plain_flag_bypasses_zellij_atuin_plugin_bridge_and_automation_socket() {
    let env = LaunchEnv {
        xdg_config_home: Some(PathBuf::from("/tmp/xdg")),
        home: Some(PathBuf::from("/tmp/home")),
        shell: Some("/usr/bin/zsh".to_string()),
        xdg_data_dirs: Some("/usr/share".to_string()),
        path: None,
    };
    let probe = FakeProbe::with_bins(&[
        ("zellij", "/usr/bin/zellij"),
        ("atuin", "/usr/bin/atuin"),
    ]);

    let plan = resolve_launch_plan(true, &StackConfig::default(), &env, &probe);

    assert_eq!(plan.mode, EffectiveStackMode::Plain);
    assert!(!plan.mode.uses_zellij());
    assert_eq!(plan.program, "/usr/bin/zsh");
    assert!(plan.args.is_empty());
    assert_eq!(
        plan.env.get("OURIO_STACK_MODE").map(String::as_str),
        Some("plain")
    );
    assert!(!plan.env.contains_key("ZELLIJ_CONFIG_DIR"));
    assert!(!plan.env.contains_key("ATUIN_CONFIG_DIR"));
    assert!(!plan.env.contains_key("XDG_DATA_DIRS"));
    assert!(plan.env_remove.contains(&"OURIO_PLUGIN_BRIDGE".to_string()));
    assert!(
        plan.env_remove
            .contains(&"OURIO_AUTOMATION_SOCKET".to_string())
    );
    assert!(!plan.plugin_bridge_enabled);
    assert!(!plan.automation_socket_enabled);
    assert!(plan.warnings.is_empty());
    assert!(plan.managed_paths.is_none());
}

#[test]
fn stack_mode_plain_in_config_bypasses_stack() -> TestResult {
    let config = parse_stack_config("[stack]\nmode = \"plain\"\n")?;
    assert_eq!(config.mode(), StackMode::Plain);

    let env = LaunchEnv {
        xdg_config_home: Some(PathBuf::from("/tmp/xdg")),
        home: Some(PathBuf::from("/tmp/home")),
        shell: Some("/bin/bash".to_string()),
        xdg_data_dirs: None,
        path: None,
    };
    let probe = FakeProbe::with_bins(&[
        ("zellij", "/usr/bin/zellij"),
        ("atuin", "/usr/bin/atuin"),
    ]);

    let plan = resolve_launch_plan(false, &config, &env, &probe);
    assert_eq!(plan.mode, EffectiveStackMode::Plain);
    assert_eq!(plan.program, "/bin/bash");
    assert!(!plan.plugin_bridge_enabled);
    assert!(!plan.automation_socket_enabled);
    assert!(plan.managed_paths.is_none());
    Ok(())
}

#[test]
fn missing_zellij_falls_back_cleanly_to_plain_shell_with_warning() {
    let env = LaunchEnv {
        xdg_config_home: Some(PathBuf::from("/tmp/xdg")),
        home: Some(PathBuf::from("/tmp/home")),
        shell: Some("/usr/bin/fish".to_string()),
        xdg_data_dirs: Some("/usr/share".to_string()),
        path: None,
    };
    let probe = FakeProbe::with_bins(&[("atuin", "/usr/bin/atuin")]);

    let plan = resolve_launch_plan(false, &StackConfig::default(), &env, &probe);

    assert_eq!(plan.mode, EffectiveStackMode::PlainFallback);
    assert!(!plan.mode.uses_zellij());
    assert_eq!(plan.program, "/usr/bin/fish");
    assert!(plan.args.is_empty());
    assert_eq!(
        plan.env.get("OURIO_STACK_MODE").map(String::as_str),
        Some("fallback-plain")
    );
    assert!(!plan.env.contains_key("ZELLIJ_CONFIG_DIR"));
    assert!(!plan.env.contains_key("ATUIN_CONFIG_DIR"));
    assert!(plan.env_remove.contains(&"ZELLIJ_CONFIG_DIR".to_string()));
    assert!(plan.env_remove.contains(&"ATUIN_CONFIG_DIR".to_string()));
    assert!(plan.warnings.contains(&StackWarning::MissingZellij));
    assert!(!plan.warnings.contains(&StackWarning::MissingAtuin));
    assert!(!plan.plugin_bridge_enabled);
    assert!(!plan.automation_socket_enabled);
}

#[test]
fn missing_atuin_launches_zellij_only_with_warning() {
    let env = LaunchEnv {
        xdg_config_home: Some(PathBuf::from("/tmp/xdg")),
        home: Some(PathBuf::from("/tmp/home")),
        shell: Some("/usr/bin/fish".to_string()),
        xdg_data_dirs: Some("/usr/share".to_string()),
        path: None,
    };
    let probe = FakeProbe::with_bins(&[("zellij", "/usr/bin/zellij")]);

    let plan = resolve_launch_plan(false, &StackConfig::default(), &env, &probe);

    assert_eq!(plan.mode, EffectiveStackMode::ZellijOnly);
    assert!(plan.mode.uses_zellij());
    assert_eq!(plan.program, "/usr/bin/zellij");
    assert_eq!(
        plan.env.get("OURIO_STACK_MODE").map(String::as_str),
        Some("degraded-no-atuin")
    );
    assert!(plan.env.contains_key("ZELLIJ_CONFIG_DIR"));
    assert!(!plan.env.contains_key("ATUIN_CONFIG_DIR"));
    assert!(!plan.env.contains_key("XDG_DATA_DIRS"));
    assert_eq!(plan.warnings, vec![StackWarning::MissingAtuin]);
}

#[test]
fn missing_both_binaries_falls_back_with_both_warnings() {
    let env = LaunchEnv {
        xdg_config_home: Some(PathBuf::from("/tmp/xdg")),
        home: Some(PathBuf::from("/tmp/home")),
        shell: None,
        xdg_data_dirs: None,
        path: None,
    };
    let probe = FakeProbe::with_bins(&[]);

    let plan = resolve_launch_plan(false, &StackConfig::default(), &env, &probe);

    assert_eq!(plan.mode, EffectiveStackMode::PlainFallback);
    assert_eq!(plan.program, "/bin/sh");
    assert!(!plan.env.contains_key("ZELLIJ_CONFIG_DIR"));
    assert!(!plan.env.contains_key("ATUIN_CONFIG_DIR"));
    assert_eq!(
        plan.warnings,
        vec![StackWarning::MissingZellij, StackWarning::MissingAtuin]
    );
}

#[test]
fn malformed_or_missing_stack_config_is_an_error_of_the_strict_loader() -> TestResult {
    let tmp = TempDir::new()?;
    let bad_path = tmp.path().join("stack.toml");
    fs::write(&bad_path, "[stack]\nmode = \"not-a-valid-mode\"\n")?;

    let err = load_stack_config(&bad_path);
    assert!(matches!(err, Err(StackError::ParseConfig { .. })));

    // There is no silently recovering loader any more (Q3): a missing file
    // is an error of the strict loader as well.
    let missing_path = tmp.path().join("does-not-exist.toml");
    let missing = load_stack_config(&missing_path);
    assert!(
        matches!(
            missing,
            Err(StackError::ReadConfig { ref source, .. })
                if source.kind() == std::io::ErrorKind::NotFound
        ),
        "{missing:?}"
    );
    Ok(())
}

#[test]
fn materialize_defaults_preserves_existing_ourio_user_edits() -> TestResult {
    let tmp = TempDir::new()?;
    let paths = ManagedPaths::from_root(tmp.path().join("ourio"));
    materialize_defaults(&paths)?;

    let custom_atuin = "auto_sync = false\n# user custom comment\n";
    fs::write(&paths.atuin_config, custom_atuin)?;

    materialize_defaults(&paths)?;
    let after = fs::read_to_string(&paths.atuin_config)?;
    assert_eq!(after, custom_atuin);
    Ok(())
}

#[test]
fn path_binary_probe_finds_executable_in_custom_path() -> TestResult {
    let tmp = TempDir::new()?;
    let bin_dir = tmp.path().join("bin");
    fs::create_dir_all(&bin_dir)?;
    let fake_zellij = bin_dir.join("zellij");
    fs::write(&fake_zellij, "#!/bin/sh\n")?;
    #[cfg(unix)]
    fs::set_permissions(&fake_zellij, fs::Permissions::from_mode(0o755))?;

    let probe = PathBinaryProbe::new(Some(bin_dir.to_string_lossy().to_string()));
    assert_eq!(probe.find_binary("zellij"), Some(fake_zellij));
    assert_eq!(probe.find_binary("atuin"), None);
    Ok(())
}

#[cfg(unix)]
#[test]
fn materialize_defaults_sets_0700_on_fish_subdirectories() -> TestResult {
    let tmp = TempDir::new()?;
    let paths = ManagedPaths::from_root(tmp.path().join("ourio"));
    materialize_defaults(&paths)?;

    let fish_dir = paths.shell_data_dir.join("fish");
    let vendor_dir = fish_dir.join("vendor_conf.d");
    for dir in [&fish_dir, &vendor_dir] {
        let mode = fs::symlink_metadata(dir)?.permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "dir {} must be 0700", dir.display());
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn materialize_defaults_rejects_symlinked_root_and_atuin_dir() -> TestResult {
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new()?;
    let outside = tmp.path().join("outside");
    fs::create_dir_all(&outside)?;

    let root_link = tmp.path().join("ourio-link");
    symlink(&outside, &root_link)?;
    let root_paths = ManagedPaths::from_root(root_link);
    let root_err = materialize_defaults(&root_paths);
    assert!(
        matches!(root_err, Err(StackError::Materialize { .. })),
        "symlinked paths.root must be rejected"
    );

    let real_root = tmp.path().join("ourio-real");
    fs::create_dir_all(&real_root)?;
    symlink(&outside, real_root.join("atuin"))?;
    let atuin_paths = ManagedPaths::from_root(real_root);
    let atuin_err = materialize_defaults(&atuin_paths);
    assert!(
        matches!(atuin_err, Err(StackError::Materialize { .. })),
        "symlinked paths.atuin_dir must be rejected"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn materialize_defaults_rejects_existing_and_dangling_file_symlinks() -> TestResult {
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new()?;
    let outside_file = tmp.path().join("outside.toml");
    fs::write(&outside_file, "secret = true\n")?;

    let paths_existing = ManagedPaths::from_root(tmp.path().join("ourio-existing"));
    fs::create_dir_all(&paths_existing.atuin_dir)?;
    symlink(&outside_file, &paths_existing.atuin_config)?;
    let err_existing = materialize_defaults(&paths_existing);
    assert!(
        matches!(err_existing, Err(StackError::Materialize { .. })),
        "existing file symlink must be rejected"
    );

    let paths_dangling = ManagedPaths::from_root(tmp.path().join("ourio-dangling"));
    fs::create_dir_all(&paths_dangling.zellij_dir)?;
    symlink(
        tmp.path().join("nonexistent-target.kdl"),
        &paths_dangling.zellij_config,
    )?;
    let err_dangling = materialize_defaults(&paths_dangling);
    assert!(
        matches!(err_dangling, Err(StackError::Materialize { .. })),
        "dangling file symlink must be rejected"
    );
    Ok(())
}

#[test]
fn plain_mode_inside_active_ourio_session_strips_stack_env_and_xdg_data_dir() {
    let xdg = PathBuf::from("/tmp/xdg");
    let ourio_shell = xdg.join("ourio/shell");
    let inherited_xdg_data =
        format!("{}:/usr/local/share:/usr/share", ourio_shell.display());
    let env = LaunchEnv {
        xdg_config_home: Some(xdg),
        home: Some(PathBuf::from("/tmp/home")),
        shell: Some("/usr/bin/fish".to_string()),
        xdg_data_dirs: Some(inherited_xdg_data),
        path: None,
    };
    let probe = FakeProbe::with_bins(&[
        ("zellij", "/usr/bin/zellij"),
        ("atuin", "/usr/bin/atuin"),
    ]);

    let plan = resolve_launch_plan(true, &StackConfig::default(), &env, &probe);
    assert_eq!(plan.mode, EffectiveStackMode::Plain);
    assert_eq!(
        plan.env.get("OURIO_STACK_MODE").map(String::as_str),
        Some("plain")
    );
    for removed in [
        "OURIO_PLUGIN_BRIDGE",
        "OURIO_AUTOMATION_SOCKET",
        "ZELLIJ_CONFIG_DIR",
        "ATUIN_CONFIG_DIR",
    ] {
        assert!(
            plan.env_remove.iter().any(|k| k == removed),
            "plain mode must remove {removed}"
        );
    }
    assert_eq!(
        plan.env.get("XDG_DATA_DIRS").map(String::as_str),
        Some("/usr/local/share:/usr/share")
    );
}

#[test]
fn plain_fallback_strips_zellij_atuin_and_shell_data_dir() {
    let xdg = PathBuf::from("/tmp/xdg");
    let ourio_shell = xdg.join("ourio/shell");
    let env = LaunchEnv {
        xdg_config_home: Some(xdg),
        home: Some(PathBuf::from("/tmp/home")),
        shell: Some("/usr/bin/fish".to_string()),
        xdg_data_dirs: Some(format!("{}:/usr/share", ourio_shell.display())),
        path: None,
    };
    let probe = FakeProbe::with_bins(&[("atuin", "/usr/bin/atuin")]);

    let plan = resolve_launch_plan(false, &StackConfig::default(), &env, &probe);
    assert_eq!(plan.mode, EffectiveStackMode::PlainFallback);
    for removed in ["ZELLIJ_CONFIG_DIR", "ATUIN_CONFIG_DIR"] {
        assert!(
            plan.env_remove.iter().any(|k| k == removed),
            "PlainFallback must remove {removed}"
        );
    }
    assert!(!plan.env.contains_key("ATUIN_CONFIG_DIR"));
    assert_eq!(
        plan.env.get("XDG_DATA_DIRS").map(String::as_str),
        Some("/usr/share")
    );
}

#[cfg(unix)]
#[test]
fn non_utf8_managed_path_degrades_cleanly_without_replacement_char() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let bad_xdg = PathBuf::from(OsStr::from_bytes(b"/tmp/xdg-\xff-ourio"));
    let env = LaunchEnv {
        xdg_config_home: Some(bad_xdg),
        home: Some(PathBuf::from("/tmp/home")),
        shell: Some("/bin/sh".to_string()),
        xdg_data_dirs: Some("/usr/share".to_string()),
        path: None,
    };
    let probe = FakeProbe::with_bins(&[
        ("zellij", "/usr/bin/zellij"),
        ("atuin", "/usr/bin/atuin"),
    ]);

    let plan = resolve_launch_plan(false, &StackConfig::default(), &env, &probe);
    assert_eq!(plan.mode, EffectiveStackMode::PlainFallback);
    assert!(plan.warnings.contains(&StackWarning::NonUtf8Path));
    assert!(!plan.program.contains('\u{FFFD}'));
    assert!(plan.args.iter().all(|a| !a.contains('\u{FFFD}')));
    assert!(plan.env.values().all(|v| !v.contains('\u{FFFD}')));
}
