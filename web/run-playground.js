import "./package-playground.js";
import { serveFixture } from "./fixture-server.js";
const { url }=await serveFixture("dist", Number(process.env.PORT||8060));
console.log(url+"playground/");
