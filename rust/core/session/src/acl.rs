//! Pure Windows folder ACL and reparse-point trust verdicts shared by host
//! components (RTSS trust checks and NVIDIA component verification).

/// SYSTEM's, the Administrators group's and TrustedInstaller's SIDs (what
/// Program Files holds).
pub const ADMINISTRATORS: [&str; 3] = [
    "S-1-5-18",
    "S-1-5-32-544",
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",
];

/// Who may change a folder, as [`security_verdict`] judges it.
#[derive(Debug)]
pub struct Security {
    pub link: bool,
    pub owner: String,
    /// Those its permissions give the [`Rights`] asked about.
    pub writers: Vec<String>,
}

/// What a folder ACL query asks who may do to a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rights {
    /// Change it or what it holds.
    Change,
    /// Move or delete what it holds, as for a drive's root, which lets
    /// users add folders, which moves nothing.
    MoveContents,
    /// That, or move or delete the folder itself, as for a folder above the
    /// cache: `C:\ProgramData` lets users add folders too.
    Move,
}

/// Whether only administrators may change `path_display`, resolving unknown
/// SIDs via `account_name`.
pub fn security_verdict(
    path_display: &str,
    security: &Security,
    account_name: impl Fn(&str) -> String,
) -> Result<(), String> {
    if security.link {
        return Err(format!("{path_display} is a link to elsewhere"));
    }
    if !ADMINISTRATORS.contains(&security.owner.as_str()) {
        return Err(format!(
            "{path_display} is owned by {}, not by SYSTEM or Administrators",
            account_name(&security.owner)
        ));
    }
    match security
        .writers
        .iter()
        .find(|sid| !ADMINISTRATORS.contains(&sid.as_str()))
    {
        Some(other) => Err(format!(
            "{path_display} can be changed by {}",
            account_name(other)
        )),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn security_verdict_allows_admins_and_rejects_links_and_non_admin_writers() {
        let ok_sec = Security {
            link: false,
            owner: "S-1-5-32-544".into(),
            writers: vec!["S-1-5-18".into()],
        };
        assert_eq!(security_verdict("C:\\Games", &ok_sec, |s| s.into()), Ok(()));

        let link_sec = Security {
            link: true,
            owner: "S-1-5-18".into(),
            writers: vec![],
        };
        assert!(
            security_verdict("C:\\Games", &link_sec, |s| s.into())
                .unwrap_err()
                .contains("link")
        );

        let user_owner = Security {
            link: false,
            owner: "S-1-5-32-545".into(),
            writers: vec![],
        };
        assert!(
            security_verdict("C:\\Games", &user_owner, |_| "BUILTIN\\Users".into())
                .unwrap_err()
                .contains("BUILTIN\\Users")
        );

        let user_writer = Security {
            link: false,
            owner: "S-1-5-18".into(),
            writers: vec!["S-1-5-32-545".into()],
        };
        assert!(
            security_verdict("C:\\Games", &user_writer, |_| "BUILTIN\\Users".into())
                .unwrap_err()
                .contains("BUILTIN\\Users")
        );
    }
}
