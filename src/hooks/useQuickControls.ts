import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { nextPowerMode, type PowerMode } from "../quickControls";

export interface QuickState {
	dnd: boolean | null;
	mic: boolean | null; // muted; null when there's no microphone
	dark: boolean | null;
	power: PowerMode | null;
}

/**
 * Live Windows state for the command center's quick buttons, read each time
 * the panel opens, and actions that change it directly.
 */
export function useQuickControls(open: boolean) {
	const [state, setState] = useState<QuickState>({ dnd: null, mic: null, dark: null, power: null });

	const refresh = useCallback(() => {
		const read = <T,>(cmd: string) => invoke<T>(cmd).catch(() => null);
		void Promise.all([
			read<boolean>("get_do_not_disturb"),
			read<boolean>("get_mic_muted"),
			read<boolean>("get_dark_mode"),
			read<PowerMode>("get_power_mode")
		]).then(([dnd, mic, dark, power]) => setState({ dnd, mic, dark, power }));
	}, []);

	useEffect(() => {
		if (open) refresh();
	}, [open, refresh]);

	// Each action shows its new state at once, then reads Windows back so a
	// change Windows refused doesn't stay on screen.
	const run = useCallback(
		(patch: Partial<QuickState>, cmd: string, args: Record<string, unknown>) => {
			setState((s) => ({ ...s, ...patch }));
			invoke(cmd, args)
				.catch((e) => console.error(`${cmd} failed:`, e))
				.finally(refresh);
		},
		[refresh]
	);

	return {
		state,
		toggleDnd: () => run({ dnd: !state.dnd }, "set_do_not_disturb", { on: !state.dnd }),
		toggleMic: () => run({ mic: !state.mic }, "set_mic_muted", { muted: !state.mic }),
		toggleDark: () => run({ dark: !state.dark }, "set_dark_mode", { dark: !state.dark }),
		cyclePower: () => {
			const mode = nextPowerMode(state.power ?? "balanced");
			run({ power: mode }, "set_power_mode", { mode });
		}
	};
}
