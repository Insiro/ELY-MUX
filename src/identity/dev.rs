//! At a dev run's first start: the installed app's settings copied into the dev folder, its tabs never.

use std::{fs, path::Path};

use anyhow::Context as _;

use super::{DEV, NAME, Variant};

/// Seeds the dev folder from the installed app's while this run is dev; a failure stops the start.
pub fn run(variant: Variant) -> anyhow::Result<()> {
    if variant != Variant::Dev {
        return Ok(());
    }
    let base = dirs::config_dir().context("dev: the platform names no config folder")?;
    seed(&base.join(NAME), &base.join(DEV))?;
    Ok(())
}

/// Copies `main`'s `settings.json` into `dev` while `dev` holds none; whether it copied.
pub fn seed(main: &Path, dev: &Path) -> anyhow::Result<bool> {
    let (from, to) = (main.join("settings.json"), dev.join("settings.json"));
    if to.exists() {
        log::debug!("dev: {} holds its own settings", dev.display());
        return Ok(false);
    }
    if !from.is_file() {
        log::info!(
            "dev: {} holds no settings; the dev run starts fresh",
            main.display()
        );
        return Ok(false);
    }
    let text = fs::read_to_string(&from)
        .with_context(|| format!("dev: cannot read {}", from.display()))?;
    fs::create_dir_all(dev).with_context(|| format!("dev: cannot create {}", dev.display()))?;
    crate::atomic::write(&to, &text, "dev")?;
    log::info!(
        "dev: copied {} into {}; its tabs stay",
        from.display(),
        to.display()
    );
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf};

    use super::super::{DEV, FORMER, NAME, Variant, bundled, former};
    use super::seed;

    fn base(name: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("elymux-dev-{name}-{}", std::process::id()));
        if base.exists() {
            fs::remove_dir_all(&base).expect("a stale test folder goes");
        }
        fs::create_dir_all(&base).expect("the test folder");
        base
    }

    #[test]
    fn only_an_executable_inside_an_app_bundle_is_bundled() {
        let yes = [
            "/Applications/ELY Mux.app/Contents/MacOS/elyterminal",
            "/x/A.app/Contents/MacOS/b",
        ];
        for exe in yes {
            assert!(bundled(PathBuf::from(exe).as_path()), "{exe}");
        }
        let no = [
            "/repo/target/release/elyterminal",
            "/repo/target/debug/deps/elyterminal-abc",
            "/x/A.app/Contents/Resources/b",
            "/x/A/Contents/MacOS/b",
            "/x/A.app/MacOS/b",
            "b",
        ];
        for exe in no {
            assert!(!bundled(PathBuf::from(exe).as_path()), "{exe}");
        }
    }

    #[test]
    fn each_variant_names_its_own_folder() {
        assert_eq!(Variant::Main.name(), NAME);
        assert_eq!(Variant::Dev.name(), DEV);
        assert_ne!(NAME, DEV);
    }

    #[test]
    fn a_first_dev_start_copies_settings_and_never_the_workspace() {
        let base = base("first");
        let (main, dev) = (base.join(NAME), base.join(DEV));
        fs::create_dir_all(&main).unwrap();
        fs::write(main.join("settings.json"), "{\"font_size\": 15}\n").unwrap();
        fs::write(main.join("workspace.json"), "{}").unwrap();
        assert!(seed(&main, &dev).unwrap());
        assert_eq!(
            fs::read_to_string(dev.join("settings.json")).unwrap(),
            "{\"font_size\": 15}\n"
        );
        assert!(!dev.join("workspace.json").exists());
        let entries = fs::read_dir(&dev).unwrap().count();
        assert_eq!(entries, 1, "the dev folder holds the settings alone");
        assert!(
            main.join("workspace.json").exists(),
            "the main folder stays"
        );
    }

    #[test]
    fn dev_settings_of_their_own_are_kept() {
        let base = base("kept");
        let (main, dev) = (base.join(NAME), base.join(DEV));
        fs::create_dir_all(&main).unwrap();
        fs::create_dir_all(&dev).unwrap();
        fs::write(main.join("settings.json"), "{\"font_size\": 15}\n").unwrap();
        fs::write(dev.join("settings.json"), "{\"font_size\": 11}\n").unwrap();
        assert!(!seed(&main, &dev).unwrap());
        assert_eq!(
            fs::read_to_string(dev.join("settings.json")).unwrap(),
            "{\"font_size\": 11}\n"
        );
    }

    #[test]
    fn no_main_settings_seed_nothing() {
        let base = base("none");
        let (main, dev) = (base.join(NAME), base.join(DEV));
        assert!(!seed(&main, &dev).unwrap());
        assert!(!dev.exists());
    }

    #[test]
    fn the_former_move_lands_in_the_main_folder_and_the_dev_seed_follows() {
        let base = base("former");
        let (old, main, dev) = (base.join(FORMER), base.join(NAME), base.join(DEV));
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("settings.json"), "{\"font_size\": 13}\n").unwrap();
        fs::write(old.join("workspace.json"), "{\"tabs\": 1}").unwrap();
        let moved = former::take(&old, &main, &|| Ok(vec![])).unwrap();
        assert_eq!(moved, former::Move::Renamed);
        assert!(!dev.exists(), "the move never touches the dev folder");
        assert!(main.join("workspace.json").exists());
        assert!(seed(&main, &dev).unwrap());
        assert!(
            !dev.join("workspace.json").exists(),
            "the tabs never reach dev"
        );
        assert!(main.join("settings.json").exists());
    }
}
