import { useState } from "react";
import { CalendarDays, CircleDot, Clock, Maximize, MoveVertical, Percent, ZoomIn } from "lucide-react";
import { t, useTranslation } from "../i18n";
import { useSettingsSync } from "../hooks/useSettingsSync";
import { parseMagnificationSize } from "../dockMagnify";
import { SettingRow } from "./SettingRow";

export type SaveSetting = (key: string, value: string | null) => Promise<boolean>;

/** A boolean setting this section owns: read from the mirror, saved through Settings' queue. */
export function useBoolSetting(key: string, fallback: boolean, saveSetting: SaveSetting) {
	const [value, setValue] = useState(() => {
		const stored = localStorage.getItem(key);
		return stored === null ? fallback : stored === "true";
	});
	useSettingsSync({ [key]: { set: (v) => setValue(v === true), defaultValue: fallback } });
	const toggle = () => {
		const next = !value;
		setValue(next);
		void saveSetting(key, String(next));
	};
	return [value, toggle] as const;
}

export function Toggle({ checked, onChange }: { checked: boolean; onChange: () => void }) {
	return (
		<label className="toggle-switch">
			<input type="checkbox" checked={checked} onChange={onChange} />
			<span className="slider"></span>
		</label>
	);
}

/** macOS Dock preferences: magnification, launch animation and open-app indicators. */
export function DockMacOptions({ saveSetting }: { saveSetting: SaveSetting }) {
	useTranslation();
	const [magnification, toggleMagnification] = useBoolSetting(
		"bloom-dock-magnification",
		false,
		saveSetting
	);
	const [bounce, toggleBounce] = useBoolSetting("bloom-dock-bounce-on-launch", true, saveSetting);
	const [indicators, toggleIndicators] = useBoolSetting(
		"bloom-dock-show-indicators",
		true,
		saveSetting
	);
	const [size, setSize] = useState(() =>
		parseMagnificationSize(localStorage.getItem("bloom-dock-magnification-size"))
	);
	useSettingsSync({
		"bloom-dock-magnification-size": {
			set: (v) => setSize(parseMagnificationSize(v)),
			defaultValue: "1.6"
		}
	});

	return (
		<>
			<div className="setting-group-label">{t("settings.macStyle.dockGroup")}</div>
			<div className="setting-group">
				<SettingRow
					previewId="dock-magnification"
					icon={ZoomIn}
					label={t("settings.macStyle.magnification")}
					desc={t("settings.macStyle.magnificationDesc")}
				>
					<Toggle checked={magnification} onChange={toggleMagnification} />
				</SettingRow>
				{magnification && (
					<SettingRow
						previewId="dock-magnification-size"
						icon={Maximize}
						label={t("settings.macStyle.magnificationSize")}
						desc={t("settings.macStyle.magnificationSizeDesc", {
							percent: Math.round(size * 100)
						})}
					>
						<input
							type="range"
							min="1.2"
							max="2"
							step="0.1"
							value={size}
							onChange={(e) => {
								const next = parseMagnificationSize(e.target.value);
								setSize(next);
								void saveSetting("bloom-dock-magnification-size", next.toFixed(1));
							}}
							className="settings-slider"
						/>
					</SettingRow>
				)}
				<SettingRow
					previewId="dock-bounce"
					icon={MoveVertical}
					label={t("settings.macStyle.bounce")}
					desc={t("settings.macStyle.bounceDesc")}
				>
					<Toggle checked={bounce} onChange={toggleBounce} />
				</SettingRow>
				<SettingRow
					previewId="dock-indicators"
					icon={CircleDot}
					label={t("settings.macStyle.indicators")}
					desc={t("settings.macStyle.indicatorsDesc")}
					divider={false}
				>
					<Toggle checked={indicators} onChange={toggleIndicators} />
				</SettingRow>
			</div>
		</>
	);
}

/** macOS menu bar clock and battery preferences for the notch. */
export function NotchMacOptions({ saveSetting }: { saveSetting: SaveSetting }) {
	useTranslation();
	const [seconds, toggleSeconds] = useBoolSetting("bloom-clock-show-seconds", false, saveSetting);
	const [date, toggleDate] = useBoolSetting("bloom-clock-show-date", false, saveSetting);
	const [percentage, togglePercentage] = useBoolSetting(
		"bloom-battery-show-percentage",
		true,
		saveSetting
	);

	return (
		<>
			<div className="setting-group-label">{t("settings.macStyle.notchGroup")}</div>
			<div className="setting-group">
				<SettingRow
					previewId="clock-seconds"
					icon={Clock}
					label={t("settings.macStyle.seconds")}
					desc={t("settings.macStyle.secondsDesc")}
				>
					<Toggle checked={seconds} onChange={toggleSeconds} />
				</SettingRow>
				<SettingRow
					previewId="clock-date"
					icon={CalendarDays}
					label={t("settings.macStyle.date")}
					desc={t("settings.macStyle.dateDesc")}
				>
					<Toggle checked={date} onChange={toggleDate} />
				</SettingRow>
				<SettingRow
					previewId="battery-percentage"
					icon={Percent}
					label={t("settings.macStyle.batteryPercentage")}
					desc={t("settings.macStyle.batteryPercentageDesc")}
					divider={false}
				>
					<Toggle checked={percentage} onChange={togglePercentage} />
				</SettingRow>
			</div>
		</>
	);
}
