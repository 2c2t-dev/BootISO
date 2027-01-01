import type { Api } from './api';
import type { Disk, Failure, Progress } from './types';

/* Development only: a computer with keys that do not exist. ?disks=0|1|3 &fail=unplugged|... &speed=20 &file=win.iso|pos.iso */
const query = new URLSearchParams(location.search);
const wait = (ms: number) => new Promise(done => setTimeout(done, ms));
const GB = 1e9;

const all: Disk[] = [
    { id: '/dev/sdb', name: 'SanDisk Ultra', size: 32 * GB, key: true, volumes: ['PHOTOS'], used: 12.4 * GB },
    { id: '/dev/sdc', name: 'Kingston DataTraveler', size: 16 * GB, key: true, volumes: [], used: null },
    { id: '/dev/sdd', name: '', size: 4 * GB, key: true, volumes: ['VIEILLE'], used: 0.2 * GB },
    { id: '/dev/sde', name: 'Samsung T7', size: 1000 * GB, key: false, volumes: ['Sauvegardes'], used: 640 * GB },
];
const count = Number(query.get('disks') ?? 1);
const disks = count === 3 ? all : all.slice(0, count);
let stopped = false;
let tell: (progress: Progress) => void = () => {};

export const fake: Api = {
    catalogue: async () => (await fetch('/api/v1/catalogue')).json(),
    disks: async () => disks,
    inspect: async path => ({ kind: /win/i.test(path) ? 'windows' : /pos/i.test(path) ? 'posready' : 'raw', size: 3.3 * GB, label: 'DEMO' }),
    create: async source => {
        stopped = false;
        const fail = query.get('fail') as Failure['reason'] | null;
        const total = 7.74 * GB;
        for (const step of ['download', 'open', 'copy', 'check'] as const) {
            if (step === 'download' && 'file' in source) continue;
            for (let i = 0; i <= 100; i += Number(query.get('speed') ?? 5)) {
                if (stopped) throw { reason: 'cancelled' } satisfies Failure;
                if (fail && (fail === 'network' ? step === 'download' : step === 'copy') && i > 55) throw { reason: fail, detail: 'essai' } satisfies Failure;
                tell({ step, done: total * i / 100, total: step === 'open' ? 0 : total });
                await wait(120);
            }
        }
        return '/home/demo/Win11.iso';
    },
    cancel: async () => { stopped = true; },
    quit: async () => { stopped = true; },
    openUrl: async url => { window.open(url); },
    close: async () => {},
    pickFile: async () => query.get('file') ?? '/home/demo/ubuntu-26.04.iso',
    onDisks: async () => () => {},
    onProgress: async then => { tell = then; return () => {}; },
    onClosing: async () => () => {},
    onDrop: async () => () => {},
};
