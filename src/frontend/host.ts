export const IMAGE_PROCESS_METHODS = [
  'image.compress',
  'image.convert',
  'image.exif.read',
  'image.exif.strip',
  'image.ocr.run',
  'image.file.preview',
  'image.output.write',
  'image.blob.begin',
  'image.blob.append',
  'image.blob.finish',
  'image.blob.cancel'
] as const;

export const IMAGE_CAPTURE_METHODS = [
  'image.capture.capabilities',
  'image.capture.prepare',
  'image.capture.commit',
  'image.capture.ocr',
  'image.capture.pin',
  'image.clipboard.copy',
  'image.capture.shortcut.get',
  'image.capture.shortcut.set',
  'image.recording.shortcut.get',
  'image.recording.shortcut.set',
  'image.recording.capabilities',
  'image.recording.prepare',
  'image.recording.start',
  'image.recording.pause',
  'image.recording.resume',
  'image.recording.stop',
  'image.recording.cancel',
  'image.recording.file.begin',
  'image.recording.file.append',
  'image.recording.file.finish',
  'image.recording.file.cancel',
  'image.recording.save',
  'image.recording.discard'
] as const;

export type ImageProcessMethod = typeof IMAGE_PROCESS_METHODS[number];
export type ImageCaptureMethod = typeof IMAGE_CAPTURE_METHODS[number];
export type ImageMethod = ImageProcessMethod | ImageCaptureMethod;
export type ImageMime = 'image/png' | 'image/jpeg' | 'image/webp';

export interface PickedImageFile {
  token: string;
  name: string;
  mime: ImageMime;
}

export interface PickedDirectory {
  token: string;
  name: string;
}

export interface PickedSavePath {
  token: string;
  name: string;
}

export interface InputRegion {
  x: number;
  y: number;
  width: number;
  height: number;
}

export type ImageEvent = Readonly<Record<string, unknown> & { type: string }>;

export interface ImageHost {
  ready(): Promise<void>;
  request<T>(method: ImageMethod, params?: unknown): Promise<T>;
  pickFiles(options: { multiple: boolean }): Promise<PickedImageFile[]>;
  pickDirectory(): Promise<PickedDirectory | null>;
  pickSavePath(options: { suggestedName: string }): Promise<PickedSavePath | null>;
  openWindow(windowId: string, payload?: unknown): Promise<void>;
  resizeWindow(size: { width: number; height: number }): Promise<void>;
  startWindowDrag(): Promise<void>;
  setInputRegion(region: InputRegion | null): Promise<void>;
  closeWindow(options?: { retain?: boolean }): Promise<void>;
  onEvent(listener: (event: ImageEvent) => void): () => void;
  dispose(): Promise<void>;
}

export function isProcessMethod(method: ImageMethod): method is ImageProcessMethod {
  return (IMAGE_PROCESS_METHODS as readonly string[]).includes(method);
}
