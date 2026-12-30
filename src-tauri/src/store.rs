//! What is different when the app comes from the Microsoft Store. The Store brings new versions itself, the data goes
//! into the folder Windows keeps for the app and removes with it, and starting with the computer has its own switch.

#[cfg(windows)]
mod package {
    use anyhow::{Result, bail};
    use std::path::PathBuf;
    use std::sync::LazyLock;
    use windows::ApplicationModel::Activation::ActivationKind;
    use windows::ApplicationModel::{AppInstance, StartupTask, StartupTaskState};
    use windows::Storage::ApplicationData;
    use windows::Win32::Foundation::APPMODEL_ERROR_NO_PACKAGE;
    use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
    use windows::core::HSTRING;

    /// The same as in `windows/store/AppxManifest.xml`
    const TASK: &str = "EntopiaStart";

    static IS_STORE: LazyLock<bool> = LazyLock::new(|| {
        let mut length = 0;
        unsafe { GetCurrentPackageFullName(&mut length, None) != APPMODEL_ERROR_NO_PACKAGE }
    });

    pub fn is_store() -> bool {
        *IS_STORE
    }

    /// Not the one that Windows copies into a backup, because the models are big and what was read is private.
    pub fn data() -> Result<PathBuf> {
        let local = PathBuf::from(ApplicationData::Current()?.LocalFolder()?.Path()?.to_os_string());
        Ok(local.with_file_name("LocalCache").join("Entopia"))
    }

    fn task() -> Result<StartupTask> {
        Ok(StartupTask::GetAsync(&HSTRING::from(TASK))?.join()?)
    }

    pub fn starts_at_login() -> bool {
        task()
            .and_then(|t| Ok(t.State()?))
            .is_ok_and(|s| s == StartupTaskState::Enabled || s == StartupTaskState::EnabledByPolicy)
    }

    pub fn start_at_login(on: bool) -> Result<()> {
        let task = task()?;
        if !on {
            return Ok(task.Disable()?);
        }
        match task.RequestEnableAsync()?.join()? {
            StartupTaskState::Enabled | StartupTaskState::EnabledByPolicy => Ok(()),
            // Only the user can take that back, and only there
            StartupTaskState::DisabledByUser => {
                bail!("You switched this off in Windows. Switch it on again in Settings under Apps, Startup")
            }
            _ => bail!("Windows doesn't allow this on your computer"),
        }
    }

    /// If the computer opened the app and not the user.
    pub fn was_started_by_windows() -> bool {
        AppInstance::GetActivatedEventArgs().and_then(|a| a.Kind()).is_ok_and(|k| k == ActivationKind::StartupTask)
    }
}

#[cfg(not(windows))]
mod package {
    use anyhow::{Result, bail};
    use std::path::PathBuf;

    pub fn is_store() -> bool {
        false
    }

    pub fn data() -> Result<PathBuf> {
        bail!("Only on Windows")
    }

    pub fn starts_at_login() -> bool {
        false
    }

    pub fn start_at_login(_on: bool) -> Result<()> {
        bail!("Only on Windows")
    }

    pub fn was_started_by_windows() -> bool {
        false
    }
}

pub use package::*;

#[cfg(test)]
mod tests {
    #[test]
    fn a_program_outside_the_store_knows_it() {
        assert!(!super::is_store());
    }
}
