export function formatLocalTime(seconds: number): string {
  const date = new Date(seconds * 1000);
  const two = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())}T${two(date.getHours())}:${two(date.getMinutes())}`;
}

export function parseFutureLocalTime(value: string, now = Date.now() / 1000): number | null {
  if (!/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$/.test(value)) return null;
  const seconds = new Date(value).getTime() / 1000;
  if (!Number.isFinite(seconds) || seconds <= now || formatLocalTime(seconds) !== value) return null;
  return seconds;
}
