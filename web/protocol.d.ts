export const MAX_BYTES: number;
export interface Scope {app:string; origin:string; tab?:number; frame?:0; document?:string; ttl?:number}
export interface Ticket {v:1; app:string; origin:string; tab:number; frame:0; document:string; connection:string; expires:number}
export type Capability = 'read'|'explain'|'safe'|'change'|'trace';
export type Ref = {id:string; generation:number};
export type Source = Ref & {name:string; kind:'memory'|'opfs'; capabilities:readonly Capability[]};
export type Change = {sequence:number; kind:'commit'|'reset'|'unknown'; bookmark?:string};
export type Trace = {
  sequence:number; at:number; durationMs:number; rows:number; dropped:number;
  origin:'app'|'inspector'; transaction:'none'|'open'|'failed';
  operation:'read'|'explain'|'execute'|'script'|'begin'|'commit'|'rollback'|'reset'|'start'|'pause'|'clear'|'resume'|'revoke';
  status:'ok'|'failed'|'busy'|'timeout'|'denied'|'limit'; consent:'off'|'metadata'|'text'|'diagnostics';
  readOnly?:true; statement?:string; diagnostic?:string;
  stats?:Partial<Record<'nodesCreated'|'nodesDeleted'|'relationshipsCreated'|'relationshipsDeleted'|'propertiesSet',number>>;
};
export type Control = 'pause'|'resume'|'clear';
export type Request = {op:'read'|'explain'; statement:string; parameters:string};
export type Failure = 'busy'|'unsupported'|'denied'|'timeout'|'failed'|'closed'|'limit'|'cancelled';
export type Frame = {v:1;connection:string} & (
  {type:'hello';ticket:Ticket}|{type:'welcome';sources:Source[]}|{type:'detach'}|
  {type:'cancel';request:number}|{type:'ack';delivery:number}|
  Ref & {request:number} & ({type:'read'|'explain';statement:string;parameters:string}|
    {type:'control';action:Control}|{type:'result';wire:string|null}|{type:'error';code:Failure})|
  Ref & {delivery:number} & ({type:'change';event:Change}|{type:'trace';event:Trace})
);
export type Notice = {type:'close'}|{type:'change';source:Source;event:Change}|{type:'trace';source:Source;event:Trace};
export interface Connection {ticket:Ticket;port:MessagePort}
export function ticket(scope:Scope):Ticket;
export function validTicket(t:unknown):t is Ticket;
export function validate(frame:unknown,t:Ticket):Frame;
export function serve(port:MessagePort,t:Ticket,owner:{
  sources():readonly Source[];
  read(source:Source, request:Request, signal:AbortSignal):Promise<string>;
  control?(source:Source, action:Control):void|Promise<void>;
  onClose?(reason:'closed'):void;
}):{close():void; change(source:Ref,event:Change):boolean; trace(source:Ref,event:Trace):boolean};
export interface Client {
  ready:Promise<readonly Source[]>; readonly sources:readonly Source[];
  close():void;
  read(source:Ref,statement:string,parameters?:string,options?:{signal?:AbortSignal;explain?:boolean}):Promise<string>;
  control(source:Ref,action:Control):Promise<null>;
  subscribe(callback:(message:Notice)=>void):()=>void;
}
export function connect(port:MessagePort,t:Ticket):Client;
export function transfer(peer:Window,origin:string,connection:Connection):void;
export function receivePort(peer:Window,origin:string,accept:(connection:Connection)=>void):()=>void;
