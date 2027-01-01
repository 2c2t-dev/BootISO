import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { open } from '@tauri-apps/plugin-dialog';
import { openUrl } from '@tauri-apps/plugin-opener';
import type { Catalogue, Choices, Disk, Info, Progress, Source } from './types';

const IMAGES = ['iso', 'img'];

/** Everything the interface asks from the application. */
export const real = {
    catalogue: () => invoke<Catalogue>('catalogue'),
    disks: () => invoke<Disk[]>('disks'),
    inspect: (path: string) => invoke<Info>('inspect', { path }),
    create: (source: Source, disk: Disk, choices: Choices) => invoke<string>('create', { source, disk, choices }),
    cancel: () => invoke<void>('cancel'),
    quit: () => invoke<void>('quit'),
    openUrl: (url: string) => openUrl(url),
    close: () => getCurrentWindow().close(),
    pickFile: () => open({ multiple: false, directory: false, filters: [{ name: 'Image disque', extensions: IMAGES }] }),
    onDisks: (then: (disks: Disk[]) => void) => listen<Disk[]>('disks', e => then(e.payload)),
    onProgress: (then: (progress: Progress) => void) => listen<Progress>('progress', e => then(e.payload)),
    onClosing: (then: () => void) => listen('closing', then),
    onDrop: (over: (inside: boolean) => void, then: (path: string) => void) => getCurrentWebview().onDragDropEvent(({ payload }) => {
        over(payload.type === 'enter' || payload.type === 'over');
        if (payload.type === 'drop' && payload.paths.length) then(payload.paths[0]);
    }),
};

export type Api = typeof real;

// In a plain browser during development, a made-up computer answers instead.
export const api: Api = import.meta.env.DEV && !('__TAURI_INTERNALS__' in window) ? (await import('./fake')).fake : real;
