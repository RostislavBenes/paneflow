use std::fs::{File, TryLockError};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock, PoisonError};

pub(crate) const ALLOW_MULTIPLE_ENV: &str = "PANEFLOW_ALLOW_MULTIPLE";
pub(crate) const INDEPENDENT_WINDOW_ENV: &str = "PANEFLOW_INDEPENDENT_WINDOW";
const OPENED_BY_A_WINDOW_ENV: &str = "PANEFLOW_OPENED_BY_A_WINDOW";

static HELD: OnceLock<File> = OnceLock::new();
static OPENED: Mutex<Vec<Child>> = Mutex::new(Vec::new());

#[derive(Debug)]
enum Claim {
    Claimed(File),
    HeldElsewhere,
    Unavailable(std::io::Error),
}

pub(crate) fn claim_or_exit() {
    if HELD.get().is_some()
        || multiple_instances_allowed(std::env::var(ALLOW_MULTIPLE_ENV).ok().as_deref())
    {
        return;
    }
    let Some(home) = paneflow_home::paneflow_home() else {
        return;
    };
    if let Some(refusal) = refusal(&home) {
        eprintln!("{refusal}");
        log::error!("instance guard: {refusal}");
        std::process::exit(1);
    }
}

pub(crate) fn open_another_window() -> std::io::Result<()> {
    let window = another_window_command(&std::env::current_exe()?).spawn()?;
    OPENED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(window);
    Ok(())
}

pub(crate) fn another_window_is_open() -> bool {
    if a_window_opened_here_still_runs() {
        return true;
    }
    HELD.get().is_none()
        && paneflow_home::paneflow_home().is_some_and(|home| {
            matches!(
                claim(&paneflow_home::window_lock_path_in(&home)),
                Claim::HeldElsewhere
            )
        })
}

pub(crate) fn opened_by_another_window() -> bool {
    std::env::var_os(OPENED_BY_A_WINDOW_ENV).is_some()
}

fn a_window_opened_here_still_runs() -> bool {
    let mut opened = OPENED.lock().unwrap_or_else(PoisonError::into_inner);
    opened.retain_mut(|window| matches!(window.try_wait(), Ok(None)));
    !opened.is_empty()
}

fn another_window_command(exe: &Path) -> Command {
    let mut command = Command::new(exe);
    command
        .env(ALLOW_MULTIPLE_ENV, "1")
        .env(INDEPENDENT_WINDOW_ENV, "1")
        .env(OPENED_BY_A_WINDOW_ENV, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        use windows_sys::Win32::System::Threading::{
            CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS,
        };
        command.stderr(Stdio::null()).creation_flags(
            CREATE_BREAKAWAY_FROM_JOB | CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS,
        );
    }
    command
}

fn refusal(home: &Path) -> Option<String> {
    let lock = paneflow_home::window_lock_path_in(home);
    match claim(&lock) {
        Claim::Claimed(file) => {
            let _ = HELD.set(file);
            None
        }
        Claim::HeldElsewhere => Some(refusal_message(home)),
        Claim::Unavailable(error) => {
            log::warn!(
                "instance guard: cannot take the window lock {} ({error})",
                lock.display()
            );
            None
        }
    }
}

fn refusal_message(home: &Path) -> String {
    format!(
        "paneflow: another Paneflow window is already open for {}.\n\
         Close the open window first, or set {ALLOW_MULTIPLE_ENV}=1 to override.",
        home.display()
    )
}

fn multiple_instances_allowed(value: Option<&str>) -> bool {
    value == Some("1")
}

fn claim(path: &Path) -> Claim {
    if let Some(parent) = path.parent()
        && let Err(error) = paneflow_home::create_private_dir_all(parent)
    {
        return Claim::Unavailable(error);
    }
    match open_lock(path).map(|file| (file.try_lock(), file)) {
        Ok((Ok(()), file)) => Claim::Claimed(file),
        Ok((Err(TryLockError::WouldBlock), _)) => Claim::HeldElsewhere,
        Ok((Err(TryLockError::Error(error)), _)) | Err(error) => Claim::Unavailable(error),
    }
}

#[cfg(unix)]
fn open_lock(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt as _;
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

#[cfg(not(unix))]
fn open_lock(path: &Path) -> std::io::Result<File> {
    paneflow_home::open_lock_file(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_window_lock_made_by_an_administrator_still_allows_one_window() {
        if paneflow_process::rights::ran_with_ordinary_rights(
            a_window_lock_made_by_an_administrator_still_allows_one_window,
        )
        .unwrap()
        {
            return;
        }
        let home = tempfile::tempdir().expect("home");
        let lock = paneflow_home::window_lock_path_in(home.path());
        drop(claim(&lock));
        let _restored = crate::administrator_files::made_by_an_administrator(&lock);

        let first = claim(&lock);
        assert!(matches!(first, Claim::Claimed(_)), "{first:?}");
        let second = claim(&lock);
        assert!(matches!(second, Claim::HeldElsewhere), "{second:?}");
    }

    use std::time::{Duration, Instant};

    #[test]
    fn only_the_documented_value_allows_multiple_instances() {
        assert!(multiple_instances_allowed(Some("1")));
        for value in [
            None,
            Some(""),
            Some("0"),
            Some("true"),
            Some("yes"),
            Some(" 1"),
        ] {
            assert!(!multiple_instances_allowed(value), "{value:?}");
        }
    }

    #[test]
    fn two_launches_racing_for_the_window_lock_let_exactly_one_continue() {
        let home = tempfile::tempdir().expect("home");
        let lock = paneflow_home::window_lock_path_in(home.path());
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let launches: Vec<_> = (0..2)
            .map(|_| {
                let lock = lock.clone();
                let barrier = std::sync::Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    claim(&lock)
                })
            })
            .collect();
        let claims: Vec<_> = launches
            .into_iter()
            .map(|launch| launch.join().expect("launch"))
            .collect();
        assert_eq!(
            claims
                .iter()
                .filter(|claim| matches!(claim, Claim::Claimed(_)))
                .count(),
            1,
            "{claims:?}"
        );
        assert_eq!(
            claims
                .iter()
                .filter(|claim| matches!(claim, Claim::HeldElsewhere))
                .count(),
            1,
            "{claims:?}"
        );
        drop(claims);
        let released_by = Instant::now() + Duration::from_secs(5);
        let reclaimed = loop {
            let claim = claim(&lock);
            if matches!(claim, Claim::Claimed(_)) || Instant::now() >= released_by {
                break claim;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(
            matches!(reclaimed, Claim::Claimed(_)),
            "an exited window never leaves a stale lock: {reclaimed:?}"
        );
    }

    #[test]
    fn another_window_starts_beside_this_one_with_its_own_selection() {
        let command = another_window_command(Path::new("paneflow"));
        let env: Vec<_> = command.get_envs().collect();
        for name in [ALLOW_MULTIPLE_ENV, INDEPENDENT_WINDOW_ENV] {
            assert!(
                env.contains(&(name.as_ref(), Some("1".as_ref()))),
                "{name} is missing from {env:?}"
            );
        }
    }

    #[test]
    fn a_held_lock_refuses_the_second_window_with_the_override_named() {
        let home = tempfile::tempdir().expect("home");
        let held = claim(&paneflow_home::window_lock_path_in(home.path()));
        assert!(matches!(held, Claim::Claimed(_)), "{held:?}");
        let refused = refusal(home.path()).expect("the second window is refused");
        assert!(
            refused.contains(&format!("{ALLOW_MULTIPLE_ENV}=1")),
            "{refused}"
        );
        assert!(
            refused.contains(&home.path().display().to_string()),
            "{refused}"
        );
        drop(held);
    }
}
