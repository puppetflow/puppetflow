import { useEffect } from 'react';
import {
    FOCUS_NODAL_NODE_EVENT,
    isFocusNodalNodeEvent,
} from '@/Domains/Flow/Pages/FlowEditor/utils/nodalEditorEvents';
import type { NodalEditorPaneProps } from '../NodalEditorPane.types';
import { useNodalCanvasController } from './useNodalCanvasController';
import { useNodalGraphController } from './useNodalGraphController';
import { useNodalInteractionsController } from './useNodalInteractionsController';

// Composes graph and interaction state into the controller consumed by NodalEditorPane.
export function useNodalEditorPaneController({
    flow,
    graph,
    graphContext = 'flow',
    functionArguments,
    graphRevision,
    onGraphChange,
    latestRun = null,
    readOnly = false,
    runProgress = null,
    onRun,
}: NodalEditorPaneProps) {
    const graphController = useNodalGraphController({
        graph,
        graphContext,
        functionArguments,
        graphRevision,
        onGraphChange,
        readOnly,
        finallyEnabled: graphContext !== 'flow' || Boolean(flow.finally_enabled),
    });
    const interactionsController = useNodalInteractionsController({
        flow,
        graphContext,
        graphController,
    });
    const canvasController = useNodalCanvasController({
        graphController,
        interactionsController,
    });
    const {
        centerViewportOnNodes,
        nodes: graphNodes,
        setCanvasMode,
        setEditingNode,
        setSelectedNodeIds,
    } = graphController;

    useEffect(() => {
        const focusNode = (event: Event) => {
            if (!isFocusNodalNodeEvent(event) || event.detail.flowId !== String(flow.id)) return;
            const node = graphNodes.find(candidate => candidate.id === event.detail.nodeId);
            if (!node) return;

            setCanvasMode('canvas');
            setSelectedNodeIds(new Set([node.id]));
            setEditingNode(node);
            window.requestAnimationFrame(() => centerViewportOnNodes([node]));
        };

        window.addEventListener(FOCUS_NODAL_NODE_EVENT, focusNode);
        return () => window.removeEventListener(FOCUS_NODAL_NODE_EVENT, focusNode);
    }, [
        centerViewportOnNodes,
        flow.id,
        graphNodes,
        setCanvasMode,
        setEditingNode,
        setSelectedNodeIds,
    ]);

    return {
        activeCategoryKey: graphController.activeCategoryKey,
        addNode: interactionsController.addNode,
        addStickyNote: interactionsController.addStickyNote,
        callEntries: graphController.callEntries,
        canvasMode: graphController.canvasMode,
        canvasRef: graphController.canvasRef,
        canvasViewActions: canvasController.canvasViewActions,
        canCopySelection: canvasController.canCopySelection,
        canPasteNodes: interactionsController.canPasteNodes,
        canSwapSelection: canvasController.canSwapSelection,
        connectionDrag: graphController.connectionDrag,
        contextMenu: graphController.contextMenu,
        currentGraph: graphController.currentGraph,
        contextNode: canvasController.contextNode,
        copySelectedNodes: interactionsController.copySelectedNodes,
        deleteNodes: interactionsController.deleteNodes,
        duplicateNode: interactionsController.duplicateNode,
        duplicateSelectedNodes: interactionsController.duplicateSelectedNodes,
        edgeDropTarget: graphController.edgeDropTarget,
        editingAutocompleteContext: interactionsController.editingAutocompleteContext,
        editingConnectedNodes: interactionsController.editingConnectedNodes,
        editingCurrentSiteUrl: interactionsController.editingCurrentSiteUrl,
        editingNodeCurrent: interactionsController.editingNodeCurrent,
        editingNodeIsFinally: interactionsController.editingNodeIsFinally,
        editingStickyNoteId: graphController.editingStickyNoteId,
        edges: graphController.visibleEdges,
        generatedCode: graphController.generatedCode,
        handleAuxClick: interactionsController.handleAuxClick,
        handleContextMenu: interactionsController.handleContextMenu,
        handleNodePointerDown: interactionsController.handleNodePointerDown,
        handlePointerDown: interactionsController.handlePointerDown,
        handlePointerMove: interactionsController.handlePointerMove,
        handlePointerUp: interactionsController.handlePointerUp,
        handlePortPointerDown: interactionsController.handlePortPointerDown,
        handleWheel: interactionsController.handleWheel,
        holdMiniMap: graphController.holdMiniMap,
        knifeDrag: graphController.knifeDrag,
        latestRun,
        miniMapFading: graphController.miniMapFading,
        nodes: graphController.visibleNodes,
        onRun,
        openNodeMenuId: graphController.openNodeMenuId,
        pasteNodesFromClipboard: interactionsController.pasteNodesFromClipboard,
        pendingConnectionTarget: graphController.pendingConnectionTarget,
        pendingEdgeInsertion: graphController.pendingEdgeInsertion,
        pickerOpen: graphController.pickerOpen,
        readOnly,
        refreshSnippets: graphController.refreshSnippets,
        releaseMiniMap: graphController.releaseMiniMap,
        renameNode: interactionsController.renameNode,
        replaceNodeCall: interactionsController.replaceNodeCall,
        resolvedTheme: graphController.resolvedTheme,
        runProgress,
        search: graphController.search,
        selectedEditableNodes: canvasController.selectedEditableNodes,
        selectedNodeIds: graphController.selectedNodeIds,
        selectionBox: graphController.selectionBox,
        setEditingNode: graphController.setEditingNode,
        setSearch: graphController.setSearch,
        setViewport: graphController.setViewport,
        showMiniMap: graphController.showMiniMap,
        snippetsRefreshing: graphController.snippetsRefreshing,
        swapSelectedNodes: interactionsController.swapSelectedNodes,
        toggleNodeDeactivation: interactionsController.toggleNodeDeactivation,
        toggleNodeOrSelectionDeactivation: interactionsController.toggleNodeOrSelectionDeactivation,
        updateNodeValue: interactionsController.updateNodeValue,
        updateStickyNote: interactionsController.updateStickyNote,
        viewport: graphController.viewport,
        visibleEntries: graphController.visibleEntries,
        flow,
    };
}

export type NodalEditorPaneController = ReturnType<typeof useNodalEditorPaneController>;
