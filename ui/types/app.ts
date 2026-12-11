// The main window's own shapes (ui/app.ts), beside what travels to and from the app: for the
// page, and for its test (tests/page/), which reads the page's globals.
import type { Watch } from './rust.ts';

/// The pages of the main window, by the id of their section.
export type View = 'watches' | 'pick' | 'edit' | 'trigger' | 'history' | 'settings';

/// A picture of the whole watched window, to drag a part of it on.
export interface Full { url: string | null; w: number; h: number }

/// The watch being made or edited: what is saved, and what belongs to the page only (taken
/// off before it is sent).
export type Draft = Watch & {
  /// the picture of the area or window as it was picked; null: the saved thumbnail
  preview?: string | null;
  full?: Full | null;
  /// why there is no `full`
  fullWhy?: string | undefined;
  /// the numbers of the area were changed after its picture was taken
  moved?: boolean;
};
