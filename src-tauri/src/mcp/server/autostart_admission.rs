use super::Server;
use std::sync::RwLockReadGuard;

impl Server {
    pub(crate) fn desktop_autostart_admission<Guard>(
        &self,
        authorize: impl FnOnce() -> Result<Guard, String>,
    ) -> Result<(RwLockReadGuard<'_, ()>, Guard), String> {
        // Native registration already owns Activity and Registration locks.
        // Refresh server authority before native admission, matching settings
        // administration; taking profile admission at entry reverses that order.
        let authority = authorize()?;
        let restore = self.manager.mcp_settings_admission()?;
        Ok((restore, authority))
    }
}
