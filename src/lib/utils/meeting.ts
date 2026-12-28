export interface Meeting {
  id: string;
  title: string;
  startedAt: string;
  endedAt: string | null;
  folder: string | null;
}

export interface Folder {
  name: string;
  meetings: Meeting[];
}

/** Unfiled meetings, then every folder by name. Meetings keep the order given. */
export function byFolder(
  meetings: Meeting[],
  names: string[]
): { unfiled: Meeting[]; folders: Folder[] } {
  const named = new Map<string, Meeting[]>(names.map((name) => [name, []]));
  const unfiled: Meeting[] = [];
  for (const meeting of meetings) {
    if (!meeting.folder) unfiled.push(meeting);
    else named.set(meeting.folder, [...(named.get(meeting.folder) ?? []), meeting]);
  }
  const folders = [...named]
    .map(([name, inside]) => ({ name, meetings: inside }))
    .sort((a, b) => a.name.localeCompare(b.name));
  return { unfiled, folders };
}

export interface MeetingSegment {
  track: 'me' | 'them';
  /** Seconds from the start of the meeting. */
  start: number;
  end: number;
  text: string;
}

/** Lines arrive out of order, and may arrive again with the stored transcript. */
export function addSegment(segments: MeetingSegment[], next: MeetingSegment): MeetingSegment[] {
  if (segments.some((s) => s.track === next.track && s.start === next.start)) return segments;
  return [...segments, next].sort((a, b) => a.start - b.start);
}

export function clock(seconds: number): string {
  const whole = Math.floor(seconds);
  return `${String(Math.floor(whole / 60)).padStart(2, '0')}:${String(whole % 60).padStart(2, '0')}`;
}

export function transcriptMarkdown(title: string, segments: MeetingSegment[]): string {
  const lines = segments.map(
    (s) => `**[${clock(s.start)}] ${s.track === 'me' ? 'Me' : 'Them'}:** ${s.text}`
  );
  return [`# ${title}`, ...lines].join('\n\n');
}

export interface Block {
  kind: 'heading' | 'item' | 'text';
  /** Alternating plain and bold runs, starting with plain. */
  runs: string[];
}

/**
 * The little Markdown the templates use. It yields text for Svelte to
 * interpolate, never HTML, so nothing said in a meeting can become markup.
 */
export function markdownBlocks(markdown: string): Block[] {
  return markdown
    .split('\n')
    .map((line) => line.trim())
    .filter(Boolean)
    .map((line) => {
      const heading = /^#{1,6}\s+(.*)$/.exec(line);
      const item = /^(?:[-*+]|\d+[.)])\s+(.*)$/.exec(line);
      const body = (heading ?? item)?.[1] ?? line;
      return {
        kind: heading ? 'heading' : item ? 'item' : 'text',
        runs: body.replace(/^\[ \]/, '☐').replace(/^\[[xX]\]/, '☑').split('**'),
      };
    });
}
