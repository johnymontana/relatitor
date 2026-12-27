import type { Connection } from "./protocol.js";
export interface MountOptions {
  container: HTMLElement;
  assets: string | URL;
  connection: Connection & {revoke?:()=>void};
  theme?: "auto"|"light"|"dark";
  onError?: (error:Error)=>void;
}
export interface Inspector { readonly ready:Promise<void>; dispose():void; focus():void }
export function mount(options:MountOptions):Inspector;
