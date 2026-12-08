import type React from 'react';
import { useCallback } from 'react';
import type { HelpEntryDef } from '@/Domains/Flow/Pages/FlowEditor/types';
import type {
    CanvasNode,
    NodeParameterValue,
} from '@/Domains/Flow/Pages/FlowEditor/Panes/NodalEditorPane/types';
import { formatToolboxNodeLabel, getSignatureArgs } from '@/Domains/Flow/Pages/FlowEditor/Panes/NodalEditorPane/utils/catalog';
import { nodeDisplayLabel, uniqueNodeLabel } from '@/Domains/Flow/Pages/FlowEditor/Panes/NodalEditorPane/utils/node';
import { defaultCallArgumentValue } from '@/Domains/Flow/Pages/FlowEditor/Panes/NodalEditorPane/utils/nodeDefaults';
import { renameNodeValuesReferences } from './nodeActions.utils';

interface UseNodeUpdateActionsOptions {
    nodes: CanvasNode[];
    readOnly: boolean;
    recordHistory: () => void;
    recordBurstHistory: (targetKey: string) => void;
    setNodes: React.Dispatch<React.SetStateAction<CanvasNode[]>>;
}

const escapeRegExp = (value: string) => value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

// A label still generated from the called entry (optionally deduplicated with a numeric suffix)
// follows the new target; a label the user typed is kept.
const hasGeneratedCallLabel = (node: CanvasNode) => {
    const label = nodeDisplayLabel(node);
    const generated = formatToolboxNodeLabel(node.entry);

    return new RegExp(`^${escapeRegExp(generated)}(-\\d+)?$`, 'i').test(label);
};

// Applies node position, size, label, and parameter updates to the graph.
export function useNodeUpdateActions({
    nodes,
    readOnly,
    recordHistory,
    recordBurstHistory,
    setNodes,
}: UseNodeUpdateActionsOptions) {
    const updateNodeValue = useCallback((
        nodeId: string,
        key: string,
        value: NodeParameterValue,
    ) => {
        if (readOnly) return;
        recordBurstHistory(`value:${nodeId}:${key}`);
        setNodes(current => current.map(node => node.id === nodeId
            ? { ...node, values: { ...node.values, [key]: value } }
            : node));
    }, [readOnly, recordBurstHistory, setNodes]);

    // Points a snippet or private function call node at another callable, keeping its id, edges
    // and the argument values whose names still exist.
    const replaceNodeCall = useCallback((nodeId: string, entry: HelpEntryDef) => {
        if (readOnly) return;
        const currentNode = nodes.find(node => node.id === nodeId);
        if (
            !currentNode
            || (currentNode.entry.name === entry.name && currentNode.localFunctionId === entry.localFunctionId)
        ) return;

        const callArguments = getSignatureArgs(entry.signature);
        const values = Object.fromEntries(callArguments.map(argument => [
            argument,
            currentNode.values[argument] ?? defaultCallArgumentValue(argument),
        ]));
        const previousLabel = nodeDisplayLabel(currentNode);
        const nextLabel = hasGeneratedCallLabel(currentNode)
            ? uniqueNodeLabel(formatToolboxNodeLabel(entry), nodes, nodeId)
            : previousLabel;

        recordHistory();
        setNodes(current => current.map(node => {
            const nextNode = node.id === nodeId
                ? {
                    ...node,
                    entry,
                    label: nextLabel,
                    callArguments,
                    values,
                    localFunctionId: entry.localFunctionId,
                }
                : node;

            return previousLabel === nextLabel
                ? nextNode
                : { ...nextNode, values: renameNodeValuesReferences(nextNode.values, previousLabel, nextLabel) };
        }));
    }, [nodes, readOnly, recordHistory, setNodes]);

    return { replaceNodeCall, updateNodeValue };
}
