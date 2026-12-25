// Keep the same bird recognizable across the list, collection and charts.
const palette = ['#e8665a', '#e07ab0', '#8fb0c4', '#c09a64', '#e3cf52', '#cdbda6', '#8d9bb0', '#c9936f', '#e6b93f', '#a78be0', '#6cc3bf', '#ee9140'];

export function birdTint(sci: string): string {
  let hash = 0;
  for (let i = 0; i < sci.length; i++) hash = (hash * 31 + sci.charCodeAt(i)) >>> 0;
  return palette[hash % palette.length];
}
