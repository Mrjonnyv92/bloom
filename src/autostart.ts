import { invoke } from "@tauri-apps/api/core";

// "Start with Windows" runs through a Task Scheduler logon task (see
// startup_entry.rs), which starts Bloom much sooner than the registry Run key.
export const isEnabled = () => invoke<boolean>("autostart_is_enabled");
export const enable = () => invoke<void>("autostart_set", { enabled: true });
export const disable = () => invoke<void>("autostart_set", { enabled: false });
