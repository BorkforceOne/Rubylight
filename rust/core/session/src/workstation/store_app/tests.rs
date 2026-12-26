//! Tests for reading Store packages: which program an entry means, what can open, name and icon.
use super::*;

const PAINT: &str = r"C:\Program Files\WindowsApps\Microsoft.Paint_11.2508.361.0_x64__8wekyb3d8bbwe\PaintApp\mspaint.exe";

fn parse(path: &str) -> StoreProgram {
    StoreProgram::parse(path).unwrap_or_else(|| panic!("{path} is a Store app"))
}

fn manifest(applications: &str) -> Vec<StoreApplication> {
    super::applications(&format!(
        r#"{}<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
         xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10"
         xmlns:uap10="http://schemas.microsoft.com/appx/manifest/uap/windows10/10"
         xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities">
  <Identity Name="Contoso.Notes" Publisher="CN=Contoso" Version="1.4.0.0" ProcessorArchitecture="x64" />
  <Properties><DisplayName>ms-resource:Package</DisplayName></Properties>
  <Applications>{applications}</Applications>
  <Capabilities><rescap:Capability Name="runFullTrust" /></Capabilities>
</Package>"#,
        '\u{feff}'
    ))
    .unwrap()
}

#[test]
fn a_store_path_names_its_package_and_program_in_every_version() {
    let old = parse(PAINT);
    assert_eq!(old.family, "Microsoft.Paint_8wekyb3d8bbwe");
    assert_eq!(old.program, r"PaintApp\mspaint.exe");
    assert_eq!(
        old.full_name,
        "Microsoft.Paint_11.2508.361.0_x64__8wekyb3d8bbwe"
    );
    // The next version, on another drive, in the case Windows happens to use.
    let new =
        parse(r"d:\windowsapps\microsoft.paint_12.0.1.0_arm64__8wekyb3d8bbwe\paintapp\MSPaint.exe");
    assert!(old.same_app(&new));
    assert!(!old.same_app(&parse(
        r"C:\Program Files\WindowsApps\Microsoft.Paint_11.2508.361.0_x64__8wekyb3d8bbwe\other.exe"
    )));
    // The same name signed by somebody else is another package.
    assert!(!old.same_app(&parse(
        r"C:\Program Files\WindowsApps\Microsoft.Paint_11.2508.361.0_x64__1234567890abc\PaintApp\mspaint.exe"
    )));
}

#[test]
fn other_paths_are_no_store_apps() {
    for path in [
        r"C:\Windows\System32\notepad.exe",
        r"C:\Users\me\WindowsApps\Microsoft.Paint_1.0.0.0_x64__8wekyb3d8bbwe\a.exe",
        r"C:\Program Files\Other\WindowsApps\Microsoft.Paint_1.0.0.0_x64__8wekyb3d8bbwe\a.exe",
        r"\\server\WindowsApps\Microsoft.Paint_1.0.0.0_x64__8wekyb3d8bbwe\a.exe",
        r"C:\Program Files\WindowsApps\Microsoft.Paint_1.0.0.0_x64__8wekyb3d8bbwe",
        r"C:\Program Files\WindowsApps\Microsoft.Paint_1.0.0.0_x64__8wekyb3d8bbwe\a.dll",
        r"C:\Program Files\WindowsApps\Microsoft.Paint_1.0.0.0_x64__8wekyb3d8bbwe\..\a.exe",
        r"C:\Program Files\WindowsApps\Microsoft.Paint_1.0_x64__8wekyb3d8bbwe\a.exe",
        r"C:\Program Files\WindowsApps\Microsoft.Paint_1.0.0.0_x64__short\a.exe",
        r"C:\Program Files\WindowsApps\Microsoft.Paint\a.exe",
        "",
    ] {
        assert_eq!(StoreProgram::parse(path), None, "{path}");
    }
}

#[test]
fn only_what_the_manifest_calls_a_desktop_program_opens() {
    let kinds = |attributes: &str| {
        manifest(&format!(
            r#"<Application Id="App" Executable="App.exe" {attributes}/>"#
        ))[0]
            .unsupported
    };
    for desktop in [
        r#"EntryPoint="Windows.FullTrustApplication""#,
        r#"EntryPoint="windows.fulltrustapplication" uap10:TrustLevel="mediumIL""#,
        r#"uap10:TrustLevel="mediumIL" uap10:RuntimeBehavior="packagedClassicApp""#,
        r#"uap10:TrustLevel="mediumIL" uap10:RuntimeBehavior="win32App""#,
    ] {
        assert_eq!(kinds(desktop), None, "{desktop}");
    }
    for (attributes, reason) in [
        // Calculator and Settings.
        (
            r#"EntryPoint="CalculatorApp.App""#,
            Unsupported::SharedWindow,
        ),
        (
            r#"EntryPoint="Notes.App" uap10:TrustLevel="mediumIL" uap10:RuntimeBehavior="windowsApp""#,
            Unsupported::SharedWindow,
        ),
        (
            r#"uap10:RuntimeBehavior="packagedClassicApp""#,
            Unsupported::SharedWindow,
        ),
        ("", Unsupported::SharedWindow),
        (
            r#"EntryPoint="Windows.FullTrustApplication" uap10:TrustLevel="appContainer""#,
            Unsupported::Sandboxed,
        ),
        (
            r#"EntryPoint="Windows.PartialTrustApplication""#,
            Unsupported::Sandboxed,
        ),
        (
            r#"uap10:TrustLevel="appContainer" uap10:RuntimeBehavior="packagedClassicApp""#,
            Unsupported::Sandboxed,
        ),
        (
            r#"EntryPoint="Windows.FullTrustApplication" uap10:TrustLevel="somethingNew""#,
            Unsupported::SharedWindow,
        ),
    ] {
        assert_eq!(kinds(attributes), Some(reason), "{attributes}");
    }
    // A web app a browser runs has no program, and a path out of the package is none.
    for application in [
        r#"<Application Id="App" uap10:HostId="Browser" />"#,
        r#"<Application Id="App" Executable="..\other.exe" EntryPoint="Windows.FullTrustApplication" />"#,
    ] {
        assert_eq!(
            manifest(application)[0].unsupported,
            Some(Unsupported::NoProgram),
            "{application}"
        );
    }
}

#[test]
fn an_entry_opens_its_own_program_of_the_installed_version_and_no_other() {
    let apps = manifest(
        r#"<Application Id="Viewer" Executable="View/Viewer.exe" EntryPoint="Contoso.App" />
           <Application Id="Notes" Executable="Notes\Notes.exe" EntryPoint="Windows.FullTrustApplication" />
           <Application Id="Both" Executable="Both.exe" EntryPoint="Contoso.App" />
           <Application Id="BothToo" Executable="both.exe" EntryPoint="Windows.FullTrustApplication" />"#,
    );
    let entry = |program: &str| {
        parse(&format!(
            r"C:\Program Files\WindowsApps\Contoso.Notes_1.0.0.0_x64__8wekyb3d8bbwe\{program}"
        ))
    };
    assert_eq!(
        program_in(&apps, &entry(r"notes\notes.EXE")),
        Ok(r"Notes\Notes.exe")
    );
    assert_eq!(program_in(&apps, &entry("Both.exe")), Ok("both.exe"));
    assert_eq!(
        program_in(&apps, &entry(r"View\Viewer.exe")),
        Err(Refusal::Unsupported(Unsupported::SharedWindow))
    );
    // Moved in an update, or a helper that is no app: never replaced by a neighbour.
    assert_eq!(
        program_in(&apps, &entry("Notes.exe")),
        Err(Refusal::Missing)
    );
    assert_eq!(program_in(&[], &entry("Notes.exe")), Err(Refusal::Missing));
}

#[test]
fn a_listed_app_has_a_name_people_know() {
    let apps = manifest(
        r#"<Application Id="App" Executable="a\Notes.exe" EntryPoint="Windows.FullTrustApplication">
             <uap:VisualElements DisplayName="ms-resource:AppName" Square44x44Logo="Assets/Logo.png" />
           </Application>
           <Application Id="Tool" Executable="Tool.exe" EntryPoint="Windows.FullTrustApplication">
             <uap:VisualElements DisplayName="Notes Tool" AppListEntry="none" Square44x44Logo="..\Logo.png" />
           </Application>"#,
    );
    assert_eq!((apps[0].listed, apps[1].listed), (true, false));
    assert_eq!(apps[0].logo, r"Assets\Logo.png");
    assert_eq!(apps[1].logo, "", "a path out of the package is no icon");
    let name = |app, only_one, resolve: fn(&str) -> Option<String>| {
        listed_name(app, only_one, "Contoso Notes", "Contoso.Notes", resolve)
    };
    assert_eq!(name(&apps[1], false, |_| None), "Notes Tool");
    assert_eq!(
        name(&apps[0], false, |address| {
            (address == "ms-resource://Contoso.Notes/Resources/AppName").then(|| "Notizen".into())
        }),
        "Notizen"
    );
    // Not found: the package's name only when it can't be mistaken for its neighbour's.
    assert_eq!(name(&apps[0], true, |_| None), "Contoso Notes");
    assert_eq!(name(&apps[0], false, |_| None), "Notes");
    assert_eq!(
        listed_name(&apps[0], true, "ms-resource:x", "Contoso.Notes", |_| None),
        "Notes"
    );
}

#[test]
fn a_text_reference_is_completed_with_its_package() {
    let addresses = |reference| text_addresses(reference, "A.B");
    assert_eq!(
        addresses("ms-resource:AppName"),
        ["ms-resource://A.B/Resources/AppName"]
    );
    assert_eq!(
        addresses("ms-resource:Texts/AppName"),
        [
            "ms-resource://A.B/Texts/AppName",
            "ms-resource://A.B/Resources/Texts/AppName"
        ]
    );
    assert_eq!(
        addresses("ms-resource:///Resources/AppName")[0],
        "ms-resource://A.B/Resources/AppName"
    );
    assert_eq!(
        addresses("MS-Resource://Other/Resources/AppName"),
        ["ms-resource://Other/Resources/AppName"]
    );
    assert!(addresses("Paint").is_empty() && addresses("ms-resource:").is_empty());
}

#[test]
fn the_icon_is_the_nearest_size_that_is_large_enough() {
    let files = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
    let logo = r"Assets\AppList.png";
    let all = files(&[
        "AppList.targetsize-256_altform-unplated.png",
        "AppList.targetsize-48.png",
        "AppList.targetsize-48_altform-unplated.png",
        "AppList.targetsize-48_altform-lightunplated.png",
        "AppList.targetsize-48_contrast-white.png",
        "AppList.targetsize-32_altform-unplated.png",
        "AppListWide.targetsize-48_altform-unplated.png",
        "AppList.scale-200.png",
        "AppList.targetsize-48_altform-unplated.txt",
    ]);
    assert_eq!(
        icon_file(logo, &all),
        Some("AppList.targetsize-48_altform-unplated.png")
    );
    let few = files(&["applist.scale-100.png", "applist.scale-200.png"]);
    assert_eq!(icon_file(logo, &few), Some("applist.scale-200.png"));
    let small = files(&["AppList.targetsize-16.png", "AppList.png"]);
    assert_eq!(icon_file(logo, &small), Some("AppList.png"));
    let foreign = files(&["AppList.contrast-black_scale-200.png", "Other.png"]);
    assert_eq!(icon_file(logo, &foreign), None);
    assert_eq!(icon_file("", &all), None);
}
