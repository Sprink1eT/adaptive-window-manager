const icons = {
  group: "M7 3h10v4H7z M3 7h18v14H3z M12 3v4 M16 3v4",
  preview: "M3 5h18v14H3z M3 9h18 M7 7h.1",
  apps: "M3 3h7v7H3z M14 3h7v7h-7z M3 14h7v7H3z M14 14h7v7h-7z",
  settings: "M3 7h4m5 0h9M3 17h10m5 0h3 M12 7a2.5 2.5 0 1 1-5 0 2.5 2.5 0 1 1 5 0 M18 17a2.5 2.5 0 1 1-5 0 2.5 2.5 0 1 1 5 0",
  pause: "M8 5v14 M16 5v14", play: "M7 4l12 8-12 8z",
  min: "M5 12h14", max: "M5 5h14v14H5z", close: "M6 6l12 12 M18 6 6 18",
  fit: "M3 9V4h5m8 0h5v5m0 6v5h-5m-8 0H3v-5 M8 9h8v6H8z",
  check: "M4 12l5 5L20 6", undo: "M9 5l-6 6 6 6 M3 11h11q7 0 7 8",
  reload: "M4 10a8 8 0 1 1 1.5 7M4 4v6h6",
  heart: "M12 20C-6 8 7 0 12 8 17 0 30 8 12 20Z",
  photo: "M3 4h18v16H3z M3 17l6-6 5 5 3-3 4 4 M16 8h.2",
  folder: "M3 6h7l2 2h9v12H3z", note: "M5 3h14v14l-4 4H5z M9 8h6 M9 12h5",
  search: "M16 16l5 5 M18 10.5a7.5 7.5 0 1 1-15 0 7.5 7.5 0 1 1 15 0",
  replay: "M12 5a8 8 0 1 1-8 8M12 2 9 5l3 3M10 10l5 3-5 3z",
  up: "M4 5h16 M12 20V9m-5 5 5-5 5 5",
};

export function Icon({ name, size = 18 }: { name: keyof typeof icons; size?: number }) {
  return <svg aria-hidden="true" width={size} height={size} viewBox="0 0 24 24" fill="none"
    stroke="currentColor" strokeWidth="1.65" strokeLinecap="round" strokeLinejoin="round">
    <path d={icons[name]}/>
  </svg>;
}
