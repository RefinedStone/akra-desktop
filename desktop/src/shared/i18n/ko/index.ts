import { common } from "./common";
import { agentUi } from "./agentUi";
import { app } from "./app";
import { commands } from "./commands";
import { conversation } from "./conversation";
import { design } from "./design";
import { git } from "./git";
import { kernel } from "./kernel";
import { rpc } from "./rpc";
import { savedViews } from "./savedViews";
import { session } from "./session";
import { shared } from "./shared";
import { sidebar } from "./sidebar";
import { views } from "./views";
import { work } from "./work";

export const ko = { ...common, ...agentUi, ...app, ...commands, ...conversation, ...design, ...git, ...kernel, ...rpc, ...savedViews, ...session, ...shared, ...sidebar, ...views, ...work };
