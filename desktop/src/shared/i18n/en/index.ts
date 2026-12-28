import { common } from "./common";
import { design } from "./design";
import { rpc } from "./rpc";
import { savedViews } from "./savedViews";
import { session } from "./session";
import { sidebar } from "./sidebar";
import { views } from "./views";

export const en = { ...common, ...design, ...rpc, ...savedViews, ...session, ...sidebar, ...views };
