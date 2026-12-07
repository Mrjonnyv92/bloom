import { useState } from "react";
import {
	Bell,
	Bluetooth,
	Gauge,
	Lock,
	type LucideIcon,
	Mic,
	Moon,
	MoonStar,
	PanelBottom,
	PanelTop,
	RotateCcw,
	ScanLine,
	Settings,
	Inbox,
	Wifi
} from "lucide-react";
import { t, useTranslation } from "../i18n";
import { useSettingsSync } from "../hooks/useSettingsSync";
import {
	BUTTON_IDS,
	type ButtonId,
	DEFAULT_BUTTONS,
	DEFAULT_PILLS,
	PILL_IDS,
	type PillId,
	parseControlList,
	toggleControl
} from "../quickControls";
import { SettingRow } from "./SettingRow";
import { type SaveSetting, Toggle } from "./MacStyleOptions";

const PILL_ICONS: Record<PillId, LucideIcon> = {
	wifi: Wifi,
	dockMode: PanelBottom,
	bluetooth: Bluetooth,
	notchMode: PanelTop
};

const BUTTON_ICONS: Record<ButtonId, LucideIcon> = {
	dnd: Moon,
	powerMode: Gauge,
	darkMode: MoonStar,
	mic: Mic,
	tray: Inbox,
	notifications: Bell,
	screenshot: ScanLine,
	lock: Lock,
	settings: Settings,
	restart: RotateCcw
};

/** One saved list of controls, with a switch per control. */
function useControlList<T extends string>(
	key: string,
	known: readonly T[],
	fallback: T[],
	saveSetting: SaveSetting
) {
	const [list, setList] = useState(() => parseControlList(localStorage.getItem(key), known, fallback));
	useSettingsSync({ [key]: { set: (v) => setList(parseControlList(v, known, fallback)), defaultValue: null } });
	const toggle = (id: T) => {
		const next = toggleControl(list, id, known);
		setList(next);
		void saveSetting(key, JSON.stringify(next));
	};
	return [list, toggle] as const;
}

/** Which tiles and round buttons the notch's control center shows. */
export function QuickControlsOptions({ saveSetting }: { saveSetting: SaveSetting }) {
	useTranslation();
	const [pills, togglePill] = useControlList("bloom-cc-pills", PILL_IDS, DEFAULT_PILLS, saveSetting);
	const [buttons, toggleButton] = useControlList("bloom-cc-buttons", BUTTON_IDS, DEFAULT_BUTTONS, saveSetting);

	return (
		<>
			<div className="setting-group-label">{t("settings.quickControls.tilesGroup")}</div>
			<div className="setting-group">
				{PILL_IDS.map((id, i) => (
					<SettingRow
						key={id}
						previewId={`cc-pill-${id}`}
						icon={PILL_ICONS[id]}
						label={t(`settings.quickControls.pill.${id}`)}
						desc={t("settings.quickControls.desc")}
						divider={i < PILL_IDS.length - 1}
					>
						<Toggle checked={pills.includes(id)} onChange={() => togglePill(id)} />
					</SettingRow>
				))}
			</div>
			<div className="setting-group-label">{t("settings.quickControls.buttonsGroup")}</div>
			<div className="setting-group">
				{BUTTON_IDS.map((id, i) => (
					<SettingRow
						key={id}
						previewId={`cc-button-${id}`}
						icon={BUTTON_ICONS[id]}
						label={t(`settings.quickControls.button.${id}`)}
						desc={t("settings.quickControls.desc")}
						divider={i < BUTTON_IDS.length - 1}
					>
						<Toggle checked={buttons.includes(id)} onChange={() => toggleButton(id)} />
					</SettingRow>
				))}
			</div>
		</>
	);
}
