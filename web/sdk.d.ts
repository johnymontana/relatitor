import type {Source, Scope, Connection, Request, Ref} from "./protocol.js";

export type Kind = Source["kind"];
export type OwnerOptions = {
  RelateDb: typeof import("@relate/relate-wasm").RelateDb;
  isWasmTrap(error:unknown):boolean;
  binding_params(wire:string):string;
  binding_result(envelope:string,explain:boolean):string;
  timeoutMs?:number;
  inspectMs?:number;
  allow?(request:Readonly<Request>):boolean;
} & ({kind:"opfs"; name:string} | {kind:"memory"});
export interface Owner {
  execute(statement:string,params?:string):Promise<string>;
  read(statement:string,params?:string):Promise<string>;
  executeScript(script:string,params?:string):Promise<string[]>;
  begin():Promise<void>;
  commit():Promise<string|undefined>;
  rollback():Promise<void>;
  reset():Promise<void>;
  connect():MessagePort;
  dispose():Promise<void>;
}
export function createOwner(options:OwnerOptions):Promise<Owner>;

export interface RegistrationOptions {
  trace?:boolean;
  name:string;
  kind:Kind;
  port:MessagePort;
  explain?:boolean;
  changes?:boolean;
}
export interface Registration {
  readonly source:Source;
  readonly trace?:{
    start(options?:{text?:boolean; diagnostics?:boolean}):void;
    pause():void;
    resume():void;
    clear():void;
    revoke():void;
  };
  revoke():void;
}
export interface Registry {
  register(options:RegistrationOptions):Registration;
  list():Source[];
  unregister(source:Ref):void;
  enable(options:Scope):Connection & {revoke():void};
  dispose():void;
}
export function createRegistry():Registry;
