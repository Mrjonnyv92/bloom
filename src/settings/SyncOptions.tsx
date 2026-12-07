import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { RefreshCw } from "lucide-react";
import { t, useTranslation } from "../i18n";
import { SettingRow } from "./SettingRow";
import { type SaveSetting, Toggle, useBoolSetting } from "./MacStyleOptions";

/** Keeps settings and dock pins the same on this user's PCs through OneDrive. */
export function SyncOptions({ saveSetting }: { saveSetting: SaveSetting }) {
	useTranslation();
	const [enabled, toggle] = useBoolSetting("bloom-settings-sync", false, saveSetting);
	// undefined while asking, null when OneDrive isn't set up on this PC.
	const [folder, setFolder] = useState<string | null | undefined>(undefined);
	useEffect(() => {
		invoke<string | null>("get_settings_sync_folder")
			.then(setFolder)
			.catch(() => setFolder(null));
	}, []);

	return (
		<>
			<div className="setting-group-label">{t("settings.sync.group")}</div>
			<div className="setting-group">
				<SettingRow
					previewId="settings-sync"
					icon={RefreshCw}
					label={t("settings.sync.label")}
					desc={
						folder === null
							? t("settings.sync.noOneDrive")
							: t("settings.sync.desc", { folder: folder ?? "" })
					}
					divider={false}
				>
					<Toggle checked={enabled} onChange={folder ? toggle : () => {}} />
				</SettingRow>
			</div>
		</>
	);
}
