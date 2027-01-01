/** One file of the GetISO catalogue. Several addresses: the same file on other servers. */
export interface IsoFile {
    edition: string | null;
    language: string | null;
    arch: string | null;
    trial: boolean;
    size: string | null;
    usb: number | null;
    sha256: string | null;
    urls: string[];
    /** Page of the publisher, when the file cannot be fetched directly. */
    page: string | null;
}

export interface Iso {
    id: number;
    key: string | null;
    name: string;
    version: string | null;
    description: string | null;
    usage: 'windows' | 'live' | 'tool' | 'install';
    windows: boolean;
    warning: string | null;
    /** Why this one does not suit a USB key. */
    note: string | null;
    color: string;
    logo: string | null;
    files: IsoFile[];
}

export interface Catalogue {
    format: number;
    needs: { title: string; iso: number; why: string }[];
    groups: { id: string; title: string; note: string | null; isos: number[] }[];
    isos: Iso[];
}

export interface Disk {
    id: string;
    name: string;
    size: number;
    key: boolean;
    volumes: string[];
    used: number | null;
}

export interface Info {
    kind: 'windows' | 'posready' | 'raw' | 'disconly';
    size: number;
    label: string;
}

export interface Choices {
    old_pc: boolean;
    local_account: boolean;
    privacy: boolean;
}

export type Source = { file: string } | { download: { urls: string[]; sha256: string | null; name: string } };

/** What goes on the key, from the catalogue or from a file of the user. */
export interface System {
    name: string;
    detail: string;
    color: string;
    logo: string | null;
    /** `xp`: the POSReady 2009 installer, for old PCs only. */
    usage: Iso['usage'] | 'xp';
    /** Bytes the key must hold, as far as known. */
    needs: number;
    /** Line under the disc. */
    origin: string;
    source: Source;
    choices: Choices;
}

export interface Progress {
    step: 'download' | 'open' | 'copy' | 'check';
    done: number;
    total: number;
}

export interface Failure {
    reason: 'cancelled' | 'denied' | 'busy' | 'unplugged' | 'too_small' | 'bad_key' | 'bad_image' | 'network' | 'other';
    detail?: string;
    needed?: number;
}
