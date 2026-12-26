// Component side of the first-run KiCad boards at weird.parts c8e8b6a, with
// Logica V2 at 88a5164.
// Each pair is one row of the Castell footprint, starting at the USB end.
export const boards = {
	logica: {
		revision: 'LOGICA V2', chip: 'CH32X035G8U6', width: 850, height: 1594,
		signals: [
			['PC14', 'PB11'], ['PC15', 'PB10'], ['PC0', 'PB9'], ['PC3', 'PB8'],
			['PA0', 'PB7'], ['PA1', 'PB6'], ['PA2', 'PB1'], ['PA3', 'PB4'],
			['PA4', 'PB3'], ['PA5', 'PB0'], ['PA6', 'PA7'],
			['PC18', 'PC19'],
		],
		bottom: ['3V3', '—', 'PC18', 'PC19', '—', '—', 'GND', '—'],
	},
	diretta: {
		revision: 'DIRETTA V1', chip: 'AG32VF303KCU6', width: 990, height: 1486,
		signals: [
			['U0_RX', 'IO19'], ['U0_TX', 'IO7'], ['IO26', 'IO14'], ['IO27', 'IO13'],
			['IO28', 'IO12'], ['IO29', 'IO11'], ['IO31', 'IO10'], ['IO1', 'IO9'], ['IO5', 'IO8'],
		],
		bottom: ['3V3', '—', 'JTMS', 'JTCK', '—', '—', 'GND', 'NRST'],
	},
	aria: {
		revision: 'ARIA V1', chip: 'CH572D', width: 1390, height: 1485,
		signals: [
			['PA9', 'PA3'], ['PA8', 'PA2'], ['PA4', 'PA11'], ['PA5', 'PA10'], ['PA6', 'PA7'],
		],
		bottom: ['3V3', '—', 'D−', 'D+', '—', '—', 'GND', '—'],
	},
};
