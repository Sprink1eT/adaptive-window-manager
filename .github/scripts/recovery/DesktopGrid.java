// Controlled Swing reference; exports only counts of visible cells.
import java.awt.*;
import java.io.*;
import java.nio.file.*;
import javax.swing.*;
import javax.swing.table.*;

public final class DesktopGrid {
    private static final int ROWS=23,COLUMNS=7;
    private final JFrame frame=new JFrame();
    private final JTable table=new JTable(ROWS,COLUMNS);
    private final JScrollPane scroll=new JScrollPane(table);
    private String last="";
    private void audit(){
        Rectangle r=scroll.getViewport().getViewRect();
        int cols=0,rows=0;
        for(int j=0;j<COLUMNS;j++){
            Rectangle c=table.getCellRect(0,j,true);
            if(c.x>=r.x && c.x+c.width<=r.x+r.width)cols++;
        }
        for(int i=0;i<ROWS;i++){
            Rectangle c=table.getCellRect(i,0,true);
            if(c.y>=r.y && c.y+c.height<=r.y+r.height)rows++;
        }
        String details="LABEL "+frame.getWidth()+" "+frame.getHeight()+" "+r.width+" "+r.height+
            " "+table.getWidth()+" "+table.getHeight()+" "+cols+" "+rows+" "+COLUMNS+" "+ROWS;
        if(!last.equals(details)){
            try{Files.writeString(Path.of("truth.dat"),details+"\n",StandardOpenOption.CREATE,StandardOpenOption.APPEND);}
            catch(IOException e){throw new UncheckedIOException(e);}
            last=details;
        }
    }
    private void show(int w,int h){
        table.setAutoResizeMode(JTable.AUTO_RESIZE_OFF);
        table.setRowHeight(21);
        for(int i=0;i<COLUMNS;i++)table.getColumnModel().getColumn(i).setPreferredWidth(114);
        for(int i=0;i<ROWS;i++)for(int j=0;j<COLUMNS;j++) table.setValueAt(i+j,i,j);
        JToolBar toolbar=new JToolBar();
        for(int i=0;i<5;i++)toolbar.add(new JButton("Item "+i));
        frame.add(toolbar,BorderLayout.NORTH);
        frame.add(scroll,BorderLayout.CENTER);
        frame.setBounds(14,14,w,h);
        frame.setDefaultCloseOperation(JFrame.DISPOSE_ON_CLOSE);
        frame.setVisible(true);
        new Timer(79,e->audit()).start();
    }
    public static void main(String[] args){
        SwingUtilities.invokeLater(()->new DesktopGrid().show(Integer.parseInt(args[0]),Integer.parseInt(args[1])));
    }
}
