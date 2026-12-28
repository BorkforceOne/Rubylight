//! Tests for profile permission repair, Nucleus copy preservation and untrusted profiles.
use super::super::*;

#[test]
fn upgrades_repair_legacy_profile_ownership_and_preserve_settings() -> Result<()> {
    if !system::elevated() {
        return Ok(());
    }
    let temp = tempfile::tempdir_in(system::program_data())?;
    system::restrict(temp.path(), true)?;
    let root = temp.path().join("Butterpollo");
    let profile = root.join("config");
    std::fs::create_dir_all(profile.join("credentials"))?;
    let settings = profile.join("sunshine.conf");
    std::fs::write(&settings, b"port=48123\n")?;
    let (_, identity) = system::run(
        &system::system32("whoami.exe"),
        &["/user", "/fo", "csv", "/nh"],
        Duration::from_secs(10),
    )?;
    let sid = identity
        .trim()
        .split(',')
        .nth(1)
        .context("whoami omitted SID")?
        .trim_matches('"');
    for path in [&root, &settings] {
        let (code, output) = system::run(
            &system::system32("icacls.exe"),
            &[
                &path.display().to_string(),
                "/setowner",
                &format!("*{sid}"),
                "/Q",
            ],
            Duration::from_secs(10),
        )?;
        assert_eq!(code, 0, "{output}");
        let (code, output) = system::run(
            &system::system32("icacls.exe"),
            &[
                &path.display().to_string(),
                "/grant:r",
                "*S-1-1-0:(F)",
                "/Q",
            ],
            Duration::from_secs(10),
        )?;
        assert_eq!(code, 0, "{output}");
    }
    assert_eq!(prepare_profile(&profile, true)?, None);
    system::trusted_tree(&root, &[])?;
    system::trusted_folder(&settings)?;
    assert_eq!(std::fs::read(&settings)?, b"port=48123\n");
    // The installed version takes the port from them until its update has started.
    let shared = acl(&settings)?;
    assert!(inherits_read(&shared), "{shared}");
    let credentials = profile.join("credentials");
    let state = profile.join("sunshine_state.json");
    std::fs::write(&state, b"{}")?;
    let previous = root.join("config.previous-1766361600-0");
    let key = previous.join("credentials").join("cakey.pem");
    std::fs::create_dir_all(key.parent().unwrap())?;
    std::fs::write(&key, b"key")?;
    // Twice: the second time everything has its rights already.
    for _ in 0..2 {
        secure_profile(&profile)?;
    }
    for (path, sid) in [
        (&root, "*S-1-1-0"),
        (&settings, "*S-1-1-0"),
        (&settings, "*S-1-5-32-545"),
        (&credentials, "*S-1-5-32-545"),
        (&state, "*S-1-5-32-545"),
        (&previous, "*S-1-5-32-545"),
        (&key, "*S-1-5-32-545"),
    ] {
        let (_, output) = system::run(
            &system::system32("icacls.exe"),
            &[&path.display().to_string(), "/findsid", sid, "/Q"],
            Duration::from_secs(10),
        )?;
        assert!(!output.contains(&path.display().to_string()), "{output}");
    }
    // A repair keeps them so for a version that says its port in a file of its own.
    let port = profile.join("port.conf");
    std::fs::write(&port, b"port = 48123\n")?;
    icacls(&port, &["/grant", "*S-1-1-0:(M)"])?;
    assert_eq!(prepare_profile(&profile, true)?, None);
    let (kept, said) = (acl(&settings)?, acl(&port)?);
    assert!(!kept.contains("(RX)"), "{kept}");
    assert!(inherits_read(&said), "{said}");
    // An earlier version that is put back finds them as it left them.
    share_settings(&profile);
    assert!(!port.exists());
    let shared = acl(&settings)?;
    assert!(inherits_read(&shared), "{shared}");
    system::trusted_folder(&settings)?;
    assert_eq!(std::fs::read(&settings)?, b"port=48123\n");
    Ok(())
}
#[test]
fn private_folders_and_files_are_restricted_directly_without_resetting_to_users_read() -> Result<()>
{
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("Butterpollo").join("config");
    let state = profile.join("sunshine_state.json");
    let previous = profile.with_file_name("config.previous-1766361600-0");
    std::fs::create_dir_all(&profile)?;
    std::fs::create_dir(&previous)?;
    std::fs::write(&state, b"{}")?;
    std::fs::write(profile.join("port.conf"), b"")?;
    let restricted = std::cell::RefCell::new(Vec::new());
    let inherited = std::cell::RefCell::new(Vec::new());
    let error = secure_profile_with(
        &profile,
        &private_in(&profile),
        |folder, users_read| {
            assert!(
                inherited.borrow().is_empty(),
                "private folders must be locked before any inherit pass"
            );
            restricted
                .borrow_mut()
                .push((folder.to_owned(), users_read));
            Ok(())
        },
        |folder| {
            inherited.borrow_mut().push(folder.to_owned());
            if folder == profile {
                bail!("resetting permissions failed (5)");
            }
            Ok(())
        },
    )
    .unwrap_err();
    assert!(format!("{error:#}").contains("resetting permissions failed"));
    assert_eq!(
        *restricted.borrow(),
        [
            (temp.path().join("Butterpollo"), true),
            (profile.clone(), true),
            (profile.join("credentials"), false),
            (profile.join("networks"), false),
            (profile.join("backups"), false),
            (profile.join("crashes"), false),
            (previous.clone(), false),
            (state, false),
        ]
    );
    assert_eq!(
        *inherited.borrow(),
        [
            profile.join("credentials"),
            profile.join("networks"),
            profile.join("backups"),
            profile.join("crashes"),
            previous,
            profile.clone(),
            temp.path().join("Butterpollo"),
        ]
    );
    Ok(())
}
#[test]
fn a_failed_step_leaves_no_later_one_out_but_a_link_does() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("Butterpollo").join("config");
    let root = profile.parent().unwrap();
    let steps = std::cell::RefCell::new(Vec::new());
    let error = secure_profile_with(
        &profile,
        &private_in(&profile),
        |folder, _| {
            steps.borrow_mut().push(folder.to_owned());
            bail!("restricting {}", folder.display())
        },
        |_| Ok(()),
    )
    .unwrap_err();
    assert_eq!(error.to_string(), format!("restricting {}", root.display()));
    let keys = profile.join("credentials");
    let networks = profile.join("networks");
    let backups = profile.join("backups");
    assert!(
        steps
            .take()
            .starts_with(&[root.into(), profile.clone(), keys, networks, backups])
    );
    if !system::elevated() {
        return Ok(());
    }
    let link = temp.path().join("link");
    system::junction(&link, temp.path(), USERS)?;
    let error = secure_profile_with(
        &profile,
        &private_in(&profile),
        |folder, _| {
            steps.borrow_mut().push(folder.to_owned());
            system::real_folder(&link)
        },
        |_| Ok(()),
    )
    .unwrap_err();
    assert!(error.to_string().contains("link is a link to"), "{error}");
    assert_eq!(steps.take(), [root]);
    std::fs::remove_dir(&link)?;
    Ok(())
}
/// Users, and an account since deleted from this PC.
const USERS: &str = "S-1-5-32-545";
const DELETED: &str = "S-1-5-21-1111111111-2222222222-3333333333-1001";
#[test]
fn what_cannot_be_restricted_does_not_keep_the_rest_from_it() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("Butterpollo");
    let profile = root.join("config");
    let previous = profile.with_file_name("config.previous-1766361600-0");
    std::fs::create_dir_all(&profile)?;
    std::fs::create_dir(&previous)?;
    for file in ["sunshine.conf", "sunshine_state.json"] {
        std::fs::write(profile.join(file), b"")?;
    }
    let secure = |refused: &[PathBuf]| {
        let (mut restricted, mut inherited) = (Vec::new(), Vec::new());
        let result = secure_profile_with(
            &profile,
            &private_in(&profile),
            |path, _| {
                restricted.push(path.to_owned());
                anyhow::ensure!(!refused.iter().any(|it| it == path), "refused");
                Ok(())
            },
            |folder| {
                inherited.push(folder.to_owned());
                Ok(())
            },
        );
        (result.is_ok(), restricted.len(), inherited)
    };
    let (secured, all, folders) = secure(&[]);
    assert!(secured);
    // Nothing for a person to act on, and no reason to stop.
    let refused = [
        profile.join("crashes"),
        previous,
        profile.join("sunshine.conf"),
    ];
    let (secured, tried, inherited) = secure(&refused);
    assert!(secured);
    assert_eq!(tried, all);
    let left: Vec<_> = (folders.iter().filter(|it| !refused.contains(it)))
        .cloned()
        .collect();
    assert_eq!(inherited, left);
    // These count, as before, but no longer keep the settings from it.
    for path in [
        root.clone(),
        profile.clone(),
        profile.join("credentials"),
        profile.join("networks"),
    ] {
        let (secured, tried, inherited) = secure(std::slice::from_ref(&path));
        assert!(!secured);
        assert_eq!(tried, all);
        assert!(!inherited.contains(&path));
        assert_eq!(inherited.len(), folders.len() - 1);
    }
    // Behind a link are somebody else's files.
    let link = temp.path().join("link");
    make_junction(&link, &profile)?;
    for (at, before) in [(&root, 1), (&profile, 2)] {
        let mut tried = 0;
        let result = secure_profile_with(
            &profile,
            &private_in(&profile),
            |path, _| {
                tried += 1;
                if path == at {
                    system::no_reparse_points(&link)?;
                }
                Ok(())
            },
            |_| bail!("nothing may change"),
        );
        let error = result.unwrap_err();
        assert!(error.is::<system::Untrusted>(), "{error:#}");
        assert_eq!(tried, before);
    }
    std::fs::remove_dir(&link)?;
    Ok(())
}
#[test]
fn a_folder_only_somebody_else_may_open_does_not_keep_the_rest_from_its_rights() -> Result<()> {
    if !system::elevated() {
        return Ok(());
    }
    // As setup is started: with them on, the folder would open.
    let _off = system::WithoutPrivileges::new()?;
    // An account that no administrator is a member of.
    const OTHER: &str = "*S-1-5-19";
    for kept in [None, Some("kept")] {
        let temp = tempfile::tempdir_in(system::program_data())?;
        let folder = temp.path().join("settings");
        let closed = folder.join("closed");
        let (beside, inside) = (folder.join("apps.json"), closed.join("file"));
        std::fs::create_dir_all(&closed)?;
        for path in [&beside, &inside] {
            std::fs::write(path, b"{}")?;
            icacls(path, &["/setowner", OTHER])?;
        }
        system::restrict(&folder, true)?;
        icacls(&closed, &["/setowner", OTHER])?;
        let only = format!("{OTHER}:(OI)(CI)(F)");
        icacls(&closed, &["/inheritance:r", "/grant:r", &only])?;
        assert!(std::fs::read_dir(&closed).is_err());
        let opaque: Vec<_> = kept.iter().map(|name| folder.join(name)).collect();
        system::inherit_contents(&folder, &opaque)?;
        system::trusted_tree(&folder, &[])?;
        assert_eq!(std::fs::read(&inside)?, b"{}");
    }
    Ok(())
}
#[test]
fn a_private_file_the_running_host_saves_meanwhile_keeps_its_rights() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("Butterpollo").join("config");
    std::fs::create_dir_all(profile.join("credentials"))?;
    std::fs::write(profile.join("apps.json"), b"{}")?;
    let state = profile.join("sunshine_state.json");
    let private = private_in(&profile);
    let mut inheriting = Vec::new();
    secure_profile_with(
        &profile,
        &private,
        |folder, _| {
            if folder == profile {
                std::fs::write(&state, b"{}")?;
            }
            Ok(())
        },
        |folder| {
            if folder == profile {
                inheriting =
                    system::inheriting(folder, &private.folders, |path| private.keeps(path))?;
            }
            Ok(())
        },
    )?;
    assert_eq!(inheriting, [(profile.join("apps.json"), false)]);
    // It is limited after all, should the host not have done so.
    assert_eq!(appeared(&profile, &private), [state]);
    Ok(())
}
#[test]
fn private_files_with_names_of_their_own_never_take_the_profiles_rights() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("Butterpollo");
    let profile = root.join("config");
    for folder in [profile.join("keys/old"), root.join("more")] {
        std::fs::create_dir_all(folder)?;
    }
    let settings = "file_state = devices.json\ncredentials_file = ../more/signin.json\npkey = \"keys/host.pem\" # mine\n";
    std::fs::write(profile.join("sunshine.conf"), settings)?;
    let mut own = [
        profile.join("devices.json"),
        profile.join("devices.json.bad.17"),
        profile.join("keys").join("host.pem"),
        root.join("more").join("signin.json"),
        profile.join("sunshine.conf"),
    ];
    for file in own.iter().take(4) {
        std::fs::write(file, b"secret")?;
    }
    std::fs::write(profile.join("keys/notes.txt"), b"")?;
    std::fs::write(profile.join("apps.json"), b"{}")?;
    let private = private_in(&profile);
    let [in_root, in_profile] = opaque_in(&profile, &root, &private);
    let mut restricted = Vec::new();
    let mut inherited = Vec::new();
    secure_profile_with(
        &profile,
        &private,
        |path, users_read| {
            if !users_read && !private.folders.iter().any(|folder| folder == path) {
                restricted.push(path.to_owned());
            }
            Ok(())
        },
        |folder| {
            let opaque = if folder == root {
                &in_root
            } else if folder == profile {
                // The running host saves its key.
                std::fs::write(profile.join("keys/.host.pem.2f1c.tmp"), b"secret")?;
                &in_profile
            } else {
                return Ok(());
            };
            inherited.extend(system::inheriting(folder, opaque, |path| {
                private.keeps(path)
            })?);
            Ok(())
        },
    )?;
    restricted.sort();
    own.sort();
    assert_eq!(restricted, own);
    // Their folders come alone, not with everything in them.
    inherited.sort();
    let mut others = [
        (profile.join("apps.json"), false),
        (profile.join("keys"), false),
        (profile.join("keys").join("notes.txt"), false),
        (profile.join("keys").join("old"), true),
        (root.join("more"), false),
    ];
    others.sort();
    assert_eq!(inherited, others);
    Ok(())
}
#[test]
fn an_import_is_for_administrators_until_its_private_files_are() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("Butterpollo");
    let profile = root.join("config");
    let steps = std::cell::RefCell::new(Vec::new());
    let run = |import: &dyn Fn() -> Result<()>| {
        steps.borrow_mut().clear();
        import_privately_with(
            &profile,
            |path, users_read| {
                steps.borrow_mut().push((path.to_owned(), users_read));
                Ok(())
            },
            |path| {
                steps.borrow_mut().push((path.to_owned(), true));
                Ok(())
            },
            import,
        )
    };
    // One that fails leaves nothing, and the folder as it was.
    assert!(run(&|| bail!("no settings")).is_err());
    assert_eq!(
        *steps.borrow(),
        [(root.clone(), false), (root.clone(), true)]
    );
    run(&|| {
        assert_eq!(*steps.borrow(), [(root.clone(), false)]);
        std::fs::create_dir_all(profile.join("credentials"))?;
        std::fs::write(profile.join("sunshine.conf"), b"")?;
        std::fs::write(profile.join("apps.json"), b"{}")?;
        Ok(())
    })?;
    assert_eq!(
        *steps.borrow(),
        [
            (root.clone(), false),
            (profile.join("credentials"), false),
            (profile.join("sunshine.conf"), false),
            (profile.clone(), true),
        ]
    );
    Ok(())
}
#[test]
fn an_import_goes_on_with_permissions_that_cannot_be_changed() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("Butterpollo").join("config");
    let mut tried = Vec::new();
    import_privately_with(
        &profile,
        |path, _| {
            tried.push(path.to_owned());
            bail!("denied")
        },
        |_| bail!("denied"),
        || {
            std::fs::create_dir_all(&profile)?;
            for file in ["sunshine.conf", "sunshine_state.json"] {
                std::fs::write(profile.join(file), b"")?;
            }
            Ok(())
        },
    )?;
    // Each one all the same.
    assert_eq!(tried.len(), 3);
    Ok(())
}
#[test]
fn an_installed_profile_is_repaired_where_it_is_whoever_may_change_it() -> Result<()> {
    // #331: an update stopped, or offered to move Rubylight away.
    if !system::elevated() {
        return Ok(());
    }
    let temp = tempfile::tempdir_in(system::program_data())?;
    let data = temp.path().join("ProgramData");
    let root = data.join("Butterpollo");
    let profile = root.join("config");
    std::fs::create_dir_all(profile.join("credentials"))?;
    let settings = profile.join("sunshine.conf");
    std::fs::write(&settings, b"port=48123\n")?;
    for (path, owner) in [(&data, USERS), (&root, USERS), (&profile, DELETED)] {
        let open = format!("O:{owner}D:(A;OICI;FA;;;WD)(A;OICI;FA;;;{DELETED})");
        system::set_permissions(path, &open)?;
    }
    icacls(&settings, &["/setowner", &format!("*{USERS}")])?;
    let above = acl(&data)?;
    assert_eq!(prepare_profile(&profile, true)?, None);
    assert_eq!(std::fs::read(&settings)?, b"port=48123\n");
    assert_eq!(std::fs::read_dir(&data)?.count(), 1, "nothing set aside");
    system::trusted_tree(&root, &[])?;
    // The folder above isn't Rubylight's.
    assert_eq!(acl(&data)?, above);
    // Nor does it stop a first installation.
    let first = data.join("Another").join("config");
    assert_eq!(prepare_profile(&first, false)?, None);
    system::trusted_tree(first.parent().unwrap(), &[])
}
#[test]
fn only_an_administrators_links_in_the_profile_are_followed() -> Result<()> {
    if !system::elevated() {
        return Ok(());
    }
    let temp = tempfile::tempdir_in(system::program_data())?;
    system::restrict(temp.path(), true)?;
    // Folders on a bigger drive.
    let drive = temp.path().join("drive");
    for folder in ["Clips", "Keys", "Settings"] {
        std::fs::create_dir_all(drive.join(folder))?;
        std::fs::write(drive.join(folder).join("file"), b"unchanged")?;
        icacls(
            &drive.join(folder),
            &["/grant", "*S-1-5-32-545:(OI)(CI)(M)"],
        )?;
    }
    let root = temp.path().join("Butterpollo");
    let profile = root.join("config");
    std::fs::create_dir_all(profile.join("media"))?;
    std::fs::write(profile.join("media/theirs"), b"")?;
    icacls(
        &profile.join("media/theirs"),
        &["/setowner", "*S-1-5-32-545"],
    )?;
    let clips = profile.join("media").join("clips");
    let keys = profile.join("credentials");
    for (link, to) in [(&clips, "Clips"), (&keys, "Keys")] {
        system::junction(link, &drive.join(to), "S-1-5-32-544")?;
    }
    let before = [acl(&drive.join("Clips"))?, acl(&drive.join("Clips/file"))?];
    assert_eq!(prepare_profile(&profile, true)?, None);
    system::trusted_folder(&profile.join("media/theirs"))?;
    // The keys are Rubylight's wherever they are, the clips' folder is the user's.
    system::trusted_tree(&drive.join("Keys"), &[])?;
    assert!(!names(&drive.join("Keys"), "*S-1-5-32-545")?);
    assert_eq!(
        [acl(&drive.join("Clips"))?, acl(&drive.join("Clips/file"))?],
        before
    );
    // The whole folder behind an administrator's link is used where it is.
    std::fs::rename(&root, drive.join("Butterpollo"))?;
    system::junction(&root, &drive.join("Butterpollo"), "S-1-5-32-544")?;
    for installed in [true, false] {
        assert_eq!(prepare_profile(&profile, installed)?, None);
    }
    // Anyone else's stops an update before it changes anything behind it.
    std::fs::remove_dir(&clips)?;
    system::junction(&clips, &drive.join("Settings"), "S-1-5-32-545")?;
    let settings = acl(&drive.join("Settings"))?;
    let error = format!("{:#}", prepare_profile(&profile, true).unwrap_err());
    assert!(error.contains("clips is a link to "), "{error}");
    assert!(error.contains("Make the link again"), "{error}");
    std::fs::remove_dir(&root)?;
    system::junction(&root, &drive.join("Settings"), "S-1-5-32-545")?;
    assert!(prepare_profile(&profile, true).is_err());
    let nested = root.join("Butterpollo/config");
    for installed in [true, false] {
        assert!(prepare_profile(&nested, installed).is_err());
    }
    assert_eq!(acl(&drive.join("Settings"))?, settings);
    assert_eq!(std::fs::read(drive.join("Settings/file"))?, b"unchanged");
    assert_eq!(std::fs::read_dir(drive.join("Settings"))?.count(), 1);
    std::fs::remove_dir(&root)?;
    Ok(())
}
/// `icacls` on `path` with `args`, which must succeed.
fn icacls(path: &Path, args: &[&str]) -> Result<()> {
    let path = path.display().to_string();
    let args: Vec<&str> = [path.as_str()]
        .into_iter()
        .chain(args.iter().copied())
        .collect();
    let (code, output) = system::run(
        &system::system32("icacls.exe"),
        &args,
        Duration::from_secs(10),
    )?;
    anyhow::ensure!(code == 0, "icacls {args:?}: {output}");
    Ok(())
}
/// Whether `path`'s permissions name `sid`.
fn names(path: &Path, sid: &str) -> Result<bool> {
    let (_, output) = system::run(
        &system::system32("icacls.exe"),
        &[&path.display().to_string(), "/findsid", sid, "/Q"],
        Duration::from_secs(10),
    )?;
    Ok(output.contains(&path.display().to_string()))
}
/// `path`'s permissions as icacls lists them.
fn acl(path: &Path) -> Result<String> {
    let (code, output) = system::run(
        &system::system32("icacls.exe"),
        &[&path.display().to_string()],
        Duration::from_secs(10),
    )?;
    anyhow::ensure!(code == 0, "{output}");
    // icacls aligns its lines with the name.
    let output = output.replace(&path.display().to_string(), "");
    Ok(output.split_whitespace().collect::<Vec<_>>().join(" "))
}
/// Whether a file with the permissions `listed` by [`acl`] may be read, but not
/// changed, as its folder says. After `/reset` with `/L`, icacls also lists what
/// the folder's entries pass on, `(OI)(CI)`, which means nothing on a file.
fn inherits_read(listed: &str) -> bool {
    listed.replace("(OI)(CI)", "").contains("(I)(RX)")
}
/// A user's Nucleus copy below `root`, in folders with the permissions
/// the host gives them (`user_copy.rs`), Users standing in for the user:
/// they may write in the copy, and own what they put there. With
/// `link_to`, that includes a junction to it.
fn nucleus_copy(root: &Path, link_to: Option<&Path>) -> Result<PathBuf> {
    let nucleus = nucleus_user_root(root);
    // The host's `ROOT`.
    system::create_restricted(&nucleus, false)?;
    let folder = nucleus.join("S-1-5-21-1");
    let copy = folder.join("0123456789abcdef");
    std::fs::create_dir(&folder)?;
    std::fs::create_dir(&copy)?;
    for (path, user) in [
        (&folder, "*S-1-5-32-545:(RX)"),
        (&copy, "*S-1-5-32-545:(OI)(CI)(M)"),
    ] {
        icacls(
            path,
            &[
                "/inheritance:r",
                "/grant:r",
                "*S-1-5-18:(OI)(CI)(F)",
                "*S-1-5-32-544:(OI)(CI)(F)",
                user,
            ],
        )?;
    }
    // Named like what setup resets in the profile: a file icacls would
    // also look for in every folder below, and a folder.
    std::fs::write(copy.join("handler.js"), b"user's")?;
    std::fs::create_dir(copy.join("config"))?;
    icacls(&copy.join("handler.js"), &["/setowner", "*S-1-5-32-545"])?;
    icacls(&copy.join("config"), &["/setowner", "*S-1-5-32-545"])?;
    if let Some(target) = link_to {
        make_junction(&copy.join("linked"), target)?;
    }
    Ok(copy)
}
/// A junction at `link` to the folder `target`.
fn make_junction(link: &Path, target: &Path) -> Result<()> {
    let (link, target) = (link.display().to_string(), target.display().to_string());
    let (code, output) = system::run(
        &system::system32("cmd.exe"),
        &["/c", "mklink", "/J", &link, &target],
        Duration::from_secs(10),
    )?;
    anyhow::ensure!(code == 0, "mklink: {output}");
    Ok(())
}
/// The copy and its folders still have the host's permissions: setup
/// changed none of them.
fn assert_nucleus_copy_kept(root: &Path, copy: &Path) -> Result<()> {
    let nucleus = nucleus_user_root(root);
    // Users may not even list the folder of everyone's copies.
    assert!(!names(&nucleus, "*S-1-5-32-545")?);
    assert!(names(copy, "*S-1-5-32-545")?);
    for theirs in [copy.join("handler.js"), copy.join("config")] {
        let error = system::trusted_folder(&theirs).unwrap_err();
        assert!(
            error.to_string().contains("must be owned by"),
            "{}: {error:#}",
            theirs.display()
        );
    }
    assert_eq!(std::fs::read(copy.join("handler.js"))?, b"user's");
    Ok(())
}
#[test]
fn reinstalls_leave_the_users_nucleus_copies_as_the_host_made_them() -> Result<()> {
    // A reinstall reset every Nucleus copy to the profile's permissions,
    // so the host could no longer write the user's copy as the user, and
    // a junction the user made in theirs failed every reinstall.
    if !system::elevated() {
        return Ok(());
    }
    let temp = tempfile::tempdir_in(system::program_data())?;
    system::restrict(temp.path(), true)?;
    let root = temp.path().join("Butterpollo");
    let profile = root.join("config");
    system::create_restricted(&root, true)?;
    std::fs::create_dir_all(profile.join("credentials"))?;
    std::fs::write(root.join("handler.js"), b"setup's")?;
    let outside = temp.path().join("outside");
    std::fs::create_dir(&outside)?;
    std::fs::write(outside.join("sunshine.conf"), b"unchanged")?;
    let copy = nucleus_copy(&root, Some(&outside))?;
    let nucleus = nucleus_user_root(&root);
    let linked = [outside.clone(), outside.join("sunshine.conf")];
    let acls = || {
        linked
            .iter()
            .map(|path| acl(path))
            .collect::<Result<Vec<_>>>()
    };
    let before = acls()?;
    // An update, then a reinstall's or a full installation's steps.
    for installed in [true, false] {
        assert_eq!(prepare_profile(&profile, installed)?, None);
    }
    secure_profile(&profile)?;
    assert_nucleus_copy_kept(&root, &copy)?;
    system::trusted_tree(&root, std::slice::from_ref(&nucleus))?;
    assert_eq!(std::fs::read(outside.join("sunshine.conf"))?, b"unchanged");
    assert_eq!(acls()?, before);
    // Somebody else's link in place of the copies' folder is refused, and
    // setup leaves it as it is.
    std::fs::remove_dir_all(&nucleus)?;
    system::junction(&nucleus, &outside, "S-1-5-32-545")?;
    for error in [
        secure_profile(&profile).unwrap_err(),
        prepare_profile(&profile, true).unwrap_err(),
    ] {
        assert!(error.to_string().contains(" is a link to "), "{error:#}");
    }
    assert!(std::fs::read_link(&nucleus).is_ok());
    assert_eq!(acls()?, before);
    std::fs::remove_dir(&nucleus)?;
    // A folder there that users may change stays as it is and stops nobody
    // (#331): the host checks each copy itself.
    std::fs::create_dir(&nucleus)?;
    icacls(&nucleus, &["/grant", "*S-1-5-32-545:(M)"])?;
    assert_eq!(prepare_profile(&profile, true)?, None);
    assert!(names(&nucleus, "*S-1-5-32-545")?);
    Ok(())
}
#[test]
fn a_legacy_repair_that_failed_partway_is_finished_by_the_next_run() -> Result<()> {
    // The repair ran only while the root had another owner: once it got
    // past the root, what it had not reached yet stayed the user's.
    if !system::elevated() {
        return Ok(());
    }
    let temp = tempfile::tempdir_in(system::program_data())?;
    system::restrict(temp.path(), true)?;
    let root = temp.path().join("Butterpollo");
    let profile = root.join("config");
    std::fs::create_dir_all(profile.join("credentials"))?;
    let library = profile.join("apps.json");
    std::fs::write(&library, b"{}")?;
    let copy = nucleus_copy(&root, None)?;
    let nucleus = nucleus_user_root(&root);
    // As earlier installers left it.
    for path in [&root, &library] {
        icacls(path, &["/setowner", "*S-1-5-32-545"])?;
    }
    icacls(&library, &["/grant", "*S-1-5-32-545:(M)"])?;
    let error = secure_profile_with(
        &profile,
        &private_in(&profile),
        |folder, users_read| {
            if std::fs::symlink_metadata(folder).is_err() {
                system::create_restricted(folder, users_read)
            } else {
                system::restrict_except(folder, users_read, std::slice::from_ref(&nucleus))
            }
        },
        |_| bail!("resetting permissions failed (5)"),
    )
    .unwrap_err();
    assert!(format!("{error:#}").contains("resetting permissions failed"));
    // The root is the service's now, its settings still the user's.
    system::trusted_folder(&profile)?;
    assert!(system::trusted_tree(&root, std::slice::from_ref(&nucleus)).is_err());
    // Every later run repairs until all of it is the service's, leaving
    // the Nucleus copies as they are.
    for _ in 0..2 {
        assert_eq!(prepare_profile(&profile, true)?, None);
        system::trusted_tree(&root, std::slice::from_ref(&nucleus))?;
        assert_nucleus_copy_kept(&root, &copy)?;
    }
    assert_eq!(std::fs::read(&library)?, b"{}");
    Ok(())
}
#[test]
fn an_interrupted_import_is_wiped_only_when_no_rubylight_exists_yet() -> Result<()> {
    // A setup that died mid-import left a partial profile that used to
    // refuse every later setup. With the journal present, the previous
    // host still there and no Rubylight service or entry yet, the retry
    // wipes the partial profile and imports again.
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("Butterpollo");
    let profile = root.join("config");
    std::fs::create_dir_all(&profile)?;
    let host = temp.path().join("Vibepollo");
    let source = host.join("config");
    std::fs::create_dir_all(&source)?;
    std::fs::write(source.join("sunshine.conf"), b"port=47989\n")?;
    let product = crate::detect::Product {
        key: "{0A1B}".into(),
        name: "Vibepollo".into(),
        version: "1.0.0".into(),
        location: Some(host.clone()),
        uninstall: None,
        quiet_uninstall: None,
        msi: true,
        root: windows::Win32::System::Registry::HKEY_LOCAL_MACHINE,
    };
    begin_import(&profile, &source)?;
    assert!(import_marker_path(&profile).is_file());
    std::fs::write(profile.join("partial.json"), b"{")?;
    let found = crate::detect::Found {
        packages: vec![product.clone()],
        ..Default::default()
    };
    recover_interrupted_import(&found, &profile)?;
    assert!(
        !profile.join("partial.json").exists(),
        "partial profile kept"
    );
    assert!(!import_marker_path(&profile).exists(), "journal kept");
    // The conservative half: once a Rubylight service exists, the same
    // journal must never wipe what may be Rubylight's own settings.
    std::fs::create_dir_all(&profile)?;
    std::fs::write(profile.join("sunshine.conf"), b"partial")?;
    begin_import(&profile, &source)?;
    let installed = crate::detect::Found {
        service_install: Some(host.clone()),
        packages: vec![product],
        ..Default::default()
    };
    recover_interrupted_import(&installed, &profile)?;
    assert!(
        profile.join("sunshine.conf").is_file(),
        "installed profile was wiped"
    );
    // The settings stay, but the stale journal is cleared here too, so later
    // setups do not re-report an import that will never resume.
    assert!(
        !import_marker_path(&profile).exists(),
        "journal kept in the service-exists branch"
    );
    Ok(())
}
#[test]
fn an_installed_profile_gone_after_setup_looked_is_an_error() -> Result<()> {
    // The repair found nothing to check and went on; the update then
    // made the profile with the permissions ProgramData gives everyone.
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("Butterpollo");
    let error = repair_profile(&root.join("config")).unwrap_err();
    assert!(
        format!("{error:#}").starts_with(&format!("checking {}", root.display())),
        "{error:#}"
    );
    assert!(!root.exists());
    Ok(())
}
#[test]
fn an_empty_settings_folder_is_replaced_not_set_aside() -> Result<()> {
    // Made on another drive for a link to it, where users may change it.
    if !system::elevated() {
        return Ok(());
    }
    let temp = tempfile::tempdir_in(system::program_data())?;
    system::restrict(temp.path(), true)?;
    let drive = temp.path().join("drive");
    let settings = drive.join("Settings");
    std::fs::create_dir_all(&settings)?;
    icacls(&settings, &["/grant", "*S-1-5-32-545:(OI)(CI)(M)"])?;
    icacls(&settings, &["/setowner", "*S-1-5-32-545"])?;
    let root = temp.path().join("Butterpollo");
    system::junction(&root, &settings, "S-1-5-32-544")?;
    assert_eq!(prepare_profile(&root.join("config"), false)?, None);
    system::trusted_tree(&settings, &[])?;
    assert_eq!(std::fs::read_dir(&drive)?.count(), 1);
    assert!(std::fs::read_link(&root).is_ok());
    // Somebody else's link is not taken for the empty folder behind it.
    std::fs::remove_dir(&root)?;
    system::junction(&root, &settings, "S-1-5-32-545")?;
    assert!(prepare_profile(&root.join("config"), false)?.is_some());
    assert!(settings.is_dir());
    Ok(())
}
#[test]
fn fresh_installs_move_an_untrusted_profile_aside_unchanged() -> Result<()> {
    // #61: a ProgramData\Butterpollo that the user owned, with no
    // Rubylight installed, stopped every fresh install.
    if !system::elevated() {
        return Ok(());
    }
    let temp = tempfile::tempdir_in(system::program_data())?;
    system::restrict(temp.path(), true)?;
    let root = temp.path().join("Butterpollo");
    let profile = root.join("config");
    std::fs::create_dir_all(&profile)?;
    std::fs::write(profile.join("sunshine.conf"), b"planted")?;
    let (code, output) = system::run(
        &system::system32("icacls.exe"),
        &[
            &root.display().to_string(),
            "/setowner",
            "*S-1-5-32-545",
            "/Q",
        ],
        Duration::from_secs(10),
    )?;
    assert_eq!(code, 0, "{output}");
    let aside = prepare_profile(&profile, false)?.context("the profile stayed")?;
    // A new root, locked down and empty, replaces it.
    system::trusted_folder(&root)?;
    assert_eq!(std::fs::read_dir(&root)?.count(), 0);
    assert_eq!(aside.parent(), Some(temp.path()));
    assert!(
        aside
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("Butterpollo.untrusted-")),
        "{}",
        aside.display()
    );
    assert_eq!(
        std::fs::read(aside.join("config/sunshine.conf"))?,
        b"planted"
    );
    assert!(system::trusted_folder(&aside).is_err());
    // A trusted profile stays where it is.
    std::fs::create_dir_all(&profile)?;
    assert_eq!(prepare_profile(&profile, false)?, None);
    assert!(profile.is_dir());
    // So is a trusted root holding something someone else owns: its owner
    // could change its permissions back.
    let (code, output) = system::run(
        &system::system32("icacls.exe"),
        &[
            &profile.display().to_string(),
            "/setowner",
            "*S-1-5-32-545",
            "/Q",
        ],
        Duration::from_secs(10),
    )?;
    assert_eq!(code, 0, "{output}");
    let child_aside = prepare_profile(&profile, false)?.context("the child stayed")?;
    // A second move, usually within the same second, gets its own name.
    assert_ne!(child_aside, aside);
    assert!(child_aside.join("config").is_dir());
    assert_eq!(std::fs::read_dir(&root)?.count(), 0);
    // A missing root is made locked down from the start, also for an
    // installed service whose profile was deleted.
    for installed in [false, true] {
        std::fs::remove_dir_all(&root)?;
        assert_eq!(prepare_profile(&profile, installed)?, None);
        system::trusted_tree(&root, &[])?;
    }
    // Something users may change or that they own moves aside too.
    let icacls = |args: &[&str]| -> Result<()> {
        let (code, output) = system::run(
            &system::system32("icacls.exe"),
            args,
            Duration::from_secs(10),
        )?;
        assert_eq!(code, 0, "{output}");
        Ok(())
    };
    let profile_text = profile.display().to_string();
    for change in [
        ["/grant", "*S-1-5-32-545:(OI)(CI)(M)"],
        ["/setowner", "*S-1-5-32-545"],
    ] {
        std::fs::create_dir(&profile)?;
        icacls(&[&profile_text, change[0], change[1], "/Q"])?;
        let error = system::trusted_tree(&root, &[]).unwrap_err();
        assert!(
            error.downcast_ref::<system::Untrusted>().is_some(),
            "{error:#}"
        );
        assert!(prepare_profile(&profile, false)?.is_some());
        assert!(!profile.exists());
    }
    // The host lets users write in their Nucleus copies and checks them
    // itself: a profile holding one stays, unless the copies' folder
    // itself is open to users.
    let nucleus = nucleus_user_root(&root);
    assert_eq!(
        nucleus,
        butterpollo_session::nucleus::install::user_root(&root)
    );
    let copy = nucleus.join("S-1-5-21-1").join("0123456789abcdef");
    std::fs::create_dir_all(&copy)?;
    std::fs::write(copy.join("handler.js"), b"user's")?;
    let copy_text = copy.display().to_string();
    icacls(&[&copy_text, "/grant", "*S-1-5-32-545:(OI)(CI)(M)", "/Q"])?;
    icacls(&[&copy_text, "/setowner", "*S-1-5-32-545", "/T", "/Q"])?;
    assert_eq!(prepare_profile(&profile, false)?, None);
    assert_eq!(std::fs::read(copy.join("handler.js"))?, b"user's");
    let nucleus_text = nucleus.display().to_string();
    icacls(&[&nucleus_text, "/grant", "*S-1-5-32-545:(M)", "/Q"])?;
    assert!(prepare_profile(&profile, false)?.is_some());
    assert!(!nucleus.exists());
    Ok(())
}
#[test]
fn folders_created_restricted_match_restricted_ones() -> Result<()> {
    if !system::elevated() {
        return Ok(());
    }
    let temp = tempfile::tempdir_in(system::program_data())?;
    system::restrict(temp.path(), true)?;
    for users_read in [true, false] {
        let created = temp.path().join(format!("created-{users_read}"));
        let restricted = temp.path().join(format!("restricted-{users_read}"));
        system::create_restricted(&created, users_read)?;
        assert!(system::create_restricted(&created, users_read).is_err());
        std::fs::create_dir(&restricted)?;
        system::restrict(&restricted, users_read)?;
        assert_eq!(acl(&created)?, acl(&restricted)?);
        system::trusted_tree(&created, &[])?;
    }
    Ok(())
}
#[test]
fn fresh_installs_move_a_linked_profile_aside_not_its_target() -> Result<()> {
    if !system::elevated() {
        return Ok(());
    }
    let temp = tempfile::tempdir_in(system::program_data())?;
    system::restrict(temp.path(), true)?;
    let outside = temp.path().join("outside");
    std::fs::create_dir(&outside)?;
    std::fs::write(outside.join("sunshine.conf"), b"unchanged")?;
    let linked = temp.path().join("linked");
    system::junction(&linked, &outside, "S-1-5-32-545")?;
    let aside = prepare_profile(&linked.join("config"), false)?.context("the link stayed")?;
    assert!(std::fs::read_link(&aside).is_ok());
    assert!(std::fs::read_link(&linked).is_err());
    system::trusted_folder(&linked)?;
    assert_eq!(std::fs::read(outside.join("sunshine.conf"))?, b"unchanged");
    assert_eq!(std::fs::read_dir(&outside)?.count(), 1);
    Ok(())
}
#[test]
fn inherit_contents_sets_admin_owner_before_resetting_permissions() -> Result<()> {
    assert_eq!(
        system::INHERIT_OPERATIONS[0].0,
        &["/setowner", "*S-1-5-32-544"]
    );
    assert_eq!(system::INHERIT_OPERATIONS[1].0, &["/reset"]);
    if !system::elevated() {
        return Ok(());
    }
    let temp = tempfile::tempdir_in(system::program_data())?;
    system::restrict(temp.path(), true)?;
    let folder = temp.path().join("restricted");
    system::create_restricted(&folder, true)?;
    let child = folder.join("locked.conf");
    std::fs::write(&child, b"secret")?;
    // Strip Administrators from the child's ACL and make Users its owner so
    // `/reset` would fail with ACCESS_DENIED unless `/setowner` runs first.
    icacls(&child, &["/setowner", "*S-1-5-32-545"])?;
    icacls(&child, &["/inheritance:r", "/grant:r", "*S-1-5-32-545:(F)"])?;
    system::inherit_contents(&folder, &[])?;
    system::trusted_folder(&child)?;
    assert_eq!(std::fs::read(&child)?, b"secret");
    Ok(())
}
#[test]
fn moved_folders_includes_linked_networks_folder() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("Butterpollo").join("config");
    let moved_networks = temp.path().join("drive").join("Networks");
    std::fs::create_dir_all(&profile)?;
    std::fs::create_dir_all(&moved_networks)?;
    let networks = profile.join("networks");
    let moved = moved_folders_with(&profile, |folder| {
        if folder == networks {
            Ok(moved_networks.clone())
        } else {
            Ok(folder.to_owned())
        }
    })?;
    assert_eq!(moved, vec![moved_networks]);
    Ok(())
}
