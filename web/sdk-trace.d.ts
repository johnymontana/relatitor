import type {Trace} from "./protocol.js";

export class TraceBuffer {
  readonly events: readonly Trace[];
  readonly dropped:number;
  readonly bytes:number;
  readonly sequence:number;
  readonly paused:boolean;
  readonly consent:Trace["consent"];
  push(event:Trace):void;
  clear():void;
}
