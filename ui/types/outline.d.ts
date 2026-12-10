// What the app hands an outline window when it makes it (`initialization_script` in
// `outline_window`, main.rs).
interface Outline {
  /// The watch's name, shown on the outline.
  name?: string;
  /// The name goes above the area; otherwise below.
  above?: boolean;
  /// Only the name, without a frame (not used on every system).
  only?: boolean;
  /// One bar of the frame.
  bar?: boolean;
}

interface Window {
  OUTLINE?: Outline;
}
