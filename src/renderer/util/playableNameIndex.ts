import { INameNode } from "../../shared/interfaces";
import { IBaseData } from "../../shared/models/dataInterfaces";

interface NameNode {
	uuid: string;
	name: string;
	isGroup: boolean;
	/** Null while the node is detached from the tree, i.e. its playable was removed. */
	parent: NameNode | null;
	children: NameNode[];
	/** Whether the children were read from the main process. A group that arrives through
	 * an event is created without them: events carry a playable, not its descendants. */
	contentsKnown: boolean;
}

/** Names of everything inside the current soundboard, kept apart from what the GroupRows
 * loaded for display: the search must find a group by the names of its contents (sounds and
 * nested groups at any depth) even when the group was never expanded. Loaded once per
 * soundboard from getContainerNames, then kept in sync from the same events as the rows. */
export default class PlayableNameIndex {
	/** The soundboard itself: the parent of the root playables. Not part of nodes. */
	private root: NameNode | null = null;
	/** Every playable seen in this soundboard, the removed ones included: a move is
	 * announced as a removal followed by an addition, and the re-added subtree must keep
	 * its names. Replaced by load. */
	private readonly nodes = new Map<string, NameNode>();

	/** Replaces the content with the direct children of the soundboard (a tree from
	 * getContainerNames). */
	load(soundboardUuid: string, children: readonly INameNode[]): void {
		this.nodes.clear();
		const root: NameNode = {
			uuid: soundboardUuid, name: "", isGroup: false, parent: null, children: [], contentsKnown: true,
		};
		this.root = root;
		root.children = children.map(child => this.attach(child, root));
	}

	/** Inserts added playables under their parent (the soundboard or a container), reusing a
	 * removed node of the same uuid. Returns the uuids of the added groups whose contents are
	 * not known yet, so the caller can fetch them. */
	add(parentUuid: string, playables: readonly IBaseData[], index?: number): string[] {
		const parent = this.containerOf(parentUuid);
		if (!parent) return [];

		const unknownContents: string[] = [];
		for (const data of playables) {
			const node: NameNode = this.nodes.get(data.uuid) ?? {
				uuid: data.uuid, name: data.name, isGroup: data.isGroup,
				parent: null, children: [], contentsKnown: false,
			};
			node.name = data.name;
			node.isGroup = data.isGroup;
			this.place(node, parent, index);
			this.nodes.set(data.uuid, node);
			if (data.isGroup && !node.contentsKnown) unknownContents.push(data.uuid);
			if (index !== undefined) index += 1;
		}
		return unknownContents;
	}

	/** Detaches a removed playable from its parent. The node and its subtree stay in the
	 * index: a move is announced as a removal followed by an addition and keeps its names. */
	remove(uuid: string): void {
		const node = this.nodes.get(uuid);
		if (node) this.detach(node);
	}

	rename(uuid: string, name: string): void {
		const node = this.nodes.get(uuid);
		if (node) node.name = name;
	}

	/** Keeps the order of a container's children in step with the backend sort. */
	sort(containerUuid: string, itemsUuids: readonly string[]): void {
		const container = this.containerOf(containerUuid);
		container?.children.sort((a, b) => itemsUuids.indexOf(a.uuid) - itemsUuids.indexOf(b.uuid));
	}

	/** Fills a group that arrived without its contents with the names fetched from the main
	 * process. Children added while the fetch was in flight are not in its result and are kept. */
	resolve(groupUuid: string, children: readonly INameNode[]): void {
		const group = this.nodes.get(groupUuid);
		if (!group) return; // Deleted meanwhile.

		const fetched = new Set(children.map(child => child.uuid));
		const late = group.children.filter(child => !fetched.has(child.uuid));
		for (const child of group.children) child.parent = null;
		group.children = children.map(child => this.attach(child, group));
		for (const child of late) this.place(child, group);
		group.contentsKnown = true;
	}

	/** Names of everything inside the playable (direct and nested children), in order.
	 * Empty for a playable the index does not know. */
	descendantNames(uuid: string): string[] {
		const names: string[] = [];
		const visit = (node: NameNode): void => {
			for (const child of node.children) {
				names.push(child.name);
				visit(child);
			}
		};
		const node = this.nodes.get(uuid);
		if (node) visit(node);
		return names;
	}

	// ---

	/** The node standing for a container: the soundboard root or a known playable. */
	private containerOf(uuid: string): NameNode | null {
		if (uuid === this.root?.uuid) return this.root;
		return this.nodes.get(uuid) ?? null;
	}

	/** Builds the node of a name tree entry, reusing the known node of the same uuid so a
	 * removed subtree is not duplicated when it reappears inside the fetched content. */
	private attach(data: INameNode, parent: NameNode): NameNode {
		const node: NameNode = this.nodes.get(data.uuid) ?? {
			uuid: data.uuid, name: data.name, isGroup: data.isGroup,
			parent: null, children: [], contentsKnown: true,
		};
		node.name = data.name;
		node.isGroup = data.isGroup;
		node.contentsKnown = true;
		node.children = data.children.map(child => this.attach(child, node));
		this.place(node, parent);
		this.nodes.set(data.uuid, node);
		return node;
	}

	/** Attaches the node at the given position of the parent's children, or at the end
	 * without an index. A node that was attached elsewhere is moved. */
	private place(node: NameNode, parent: NameNode, index?: number): void {
		this.detach(node);
		node.parent = parent;
		if (index === undefined) parent.children.push(node);
		else parent.children.splice(Math.min(index, parent.children.length), 0, node);
	}

	private detach(node: NameNode): void {
		if (!node.parent) return;
		const siblings = node.parent.children;
		siblings.splice(siblings.indexOf(node), 1);
		node.parent = null;
	}
}
